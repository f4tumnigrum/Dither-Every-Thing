//! `print.*` nodes through `dither_nodes::testing::run`.

use std::sync::Arc;

use dither_base::Plane;
use dither_graph::Value;
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, indices, ramp, run};
use serde_json::json;

fn mask(plane: Plane<f32>) -> Value {
    Value::Mask(Arc::new(plane))
}

fn flat_rgb(w: u32, h: u32, rgb: [f32; 3]) -> Value {
    let planes = rgb.map(|v| Plane::new(w, h, v)).to_vec();
    Value::Image(Arc::new(image_of(planes, None).unwrap()))
}

fn mask_of(value: &Value) -> &Plane<f32> {
    value.as_mask().expect("a mask")
}

fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    sum / n as f32
}

#[test]
fn every_print_node_has_unique_ids() {
    let registry = builtins();
    for kind in [
        "print.screen",
        "print.cmyk",
        "print.spot",
        "print.overprint",
        "print.plate",
        "print.dot_gain",
        "print.mosaic",
    ] {
        let meta = registry.latest(kind).unwrap_or_else(|| panic!("{kind}")).meta();
        for (i, p) in meta.params.iter().enumerate() {
            assert!(meta.params[..i].iter().all(|q| q.id != p.id), "{kind}: {}", p.id);
        }
    }
}

#[test]
fn screen_turns_tone_into_dots_of_the_right_coverage() {
    let registry = builtins();
    let out = run(
        &registry,
        "print.screen",
        &[("lpi", json!(75)), ("dpi", json!(600)), ("angle", json!(15))],
        &[None, Some(mask(Plane::new(96, 96, 0.4)))],
    )
    .unwrap();
    let plate = indices(&out[0]);
    assert!(plate.as_slice().iter().all(|&i| i < 2));
    let coverage = mean(plate.as_slice().iter().map(|&i| f32::from(i)));
    assert!((coverage - 0.4).abs() < 0.03, "{coverage}");
    let Value::ThresholdMap(map) = &out[1] else {
        panic!("not a threshold map")
    };
    assert!(map.thresholds.width() > 8);

    // An image input screens its darkness; FM works too.
    let fm = run(
        &registry,
        "print.screen",
        &[("screen", json!("fm")), ("fm_size", json!(16)), ("fm_dot", json!(2))],
        &[Some(ramp(64, 16)), None],
    )
    .unwrap();
    let plate = indices(&fm[0]);
    let left = mean(
        (0..16)
            .flat_map(|y| (0..8).map(move |x| (x, y)))
            .map(|(x, y)| f32::from(plate.get(x, y))),
    );
    let right = mean(
        (0..16)
            .flat_map(|y| (56..64).map(move |x| (x, y)))
            .map(|(x, y)| f32::from(plate.get(x, y))),
    );
    assert!(left > 0.8 && right < 0.2, "{left} {right}");

    assert!(run(&registry, "print.screen", &[], &[None, None]).is_err());
}

#[test]
fn cmyk_separates_primaries_and_previews_them() {
    let registry = builtins();
    let out = run(&registry, "print.cmyk", &[], &[Some(flat_rgb(4, 4, [0.0, 1.0, 1.0]))]).unwrap();
    assert_eq!(out.len(), 5);
    let [c, m, y, k] = [0, 1, 2, 3].map(|i| mask_of(&out[i]).get(1, 1));
    assert!((c - 1.0).abs() < 1e-5 && m.abs() < 1e-5 && y.abs() < 1e-5 && k.abs() < 1e-5);
    let preview = out[4].as_image().unwrap();
    let px = |p: usize| preview.planes()[p].get(2, 2);
    assert!(px(0) < 1e-4 && (px(1) - 1.0).abs() < 1e-4 && (px(2) - 1.0).abs() < 1e-4);

    let colourful = run(
        &registry,
        "print.cmyk",
        &[("ink_limit", json!(260))],
        &[Some(chart(24, 24))],
    )
    .unwrap();
    let total = (0..24 * 24).map(|i| {
        let (x, y) = (i % 24, i / 24);
        (0..4).map(|p| mask_of(&colourful[p]).get(x, y)).sum::<f32>()
    });
    assert!(total.fold(0.0f32, f32::max) <= 2.6 + 1e-4);
}

#[test]
fn spot_separation_previews_close_to_the_input() {
    let registry = builtins();
    let palette = run(
        &registry,
        "source.palette",
        &[("palette", json!("#0078bf,#ff48b0,#ffe800"))],
        &[],
    )
    .unwrap();
    let out = run(
        &registry,
        "print.spot",
        &[("lut_size", json!(9))],
        &[Some(chart(16, 12)), Some(palette[0].clone())],
    )
    .unwrap();
    assert_eq!(out.len(), 5);
    // The fourth plate is empty with three inks.
    assert!(mask_of(&out[3]).as_slice().iter().all(|&v| v == 0.0));
    assert!(mask_of(&out[0]).as_slice().iter().any(|&v| v > 0.2));
    assert!(out[4].as_image().is_some());

    // Two default inks, without a palette.
    let two = run(
        &registry,
        "print.spot",
        &[("lut_size", json!(5))],
        &[Some(ramp(8, 4)), None],
    )
    .unwrap();
    assert!(mask_of(&two[2]).as_slice().iter().all(|&v| v == 0.0));
}

#[test]
fn overprint_misregisters_and_grains() {
    let registry = builtins();
    let dot = Plane::from_fn(16, 16, |x, y| {
        f32::from(u8::from((6..10).contains(&x) && (6..10).contains(&y)))
    });
    let out = run(
        &registry,
        "print.overprint",
        &[("ink1", json!("#000000")), ("offset1", json!([3, 0]))],
        &[Some(mask(dot.clone())), None, None, None, None],
    )
    .unwrap();
    let image = out[0].as_image().unwrap();
    let red = &image.planes()[0];
    // The dot at x 6..10 lands at 9..13.
    assert!(red.get(9, 7) < 0.01 && red.get(12, 7) < 0.01 && red.get(7, 7) > 0.99 && red.get(13, 7) > 0.99);

    let grain = |seed: u64| {
        run(
            &registry,
            "print.overprint",
            &[("grain", json!(60)), ("seed", json!(seed))],
            &[Some(mask(Plane::new(16, 16, 1.0))), None, None, None, None],
        )
        .unwrap()[0]
            .as_image()
            .unwrap()
            .planes()[0]
            .clone()
    };
    assert_eq!(grain(1), grain(1));
    assert_ne!(grain(1), grain(2));
    assert!(run(&registry, "print.overprint", &[], &[None, None, None, None, None]).is_err());
}

#[test]
fn plate_limits_dots_adds_marks_and_inverts() {
    let registry = builtins();
    let tint = Plane::from_fn(60, 40, |x, _| x as f32 / 59.0);
    let plain = run(
        &registry,
        "print.plate",
        &[
            ("margin", json!(0)),
            ("lpi", json!(75)),
            ("min_dot", json!(10)),
            ("max_dot", json!(90)),
        ],
        &[Some(mask(tint.clone()))],
    )
    .unwrap();
    let plate = indices(&plain[0]);
    assert_eq!((plate.width(), plate.height()), (60, 40));
    // The lightest columns (under half the minimum dot) stay paper.
    assert!((0..40).all(|y| (0..3).all(|x| plate.get(x, y) == 0)));

    let marked = run(
        &registry,
        "print.plate",
        &[("margin", json!(4))],
        &[Some(mask(tint.clone()))],
    )
    .unwrap();
    let marked = indices(&marked[0]);
    let border = (4.0f64 / 25.4 * 600.0).round() as u32;
    assert_eq!((marked.width(), marked.height()), (60 + 2 * border, 40 + 2 * border));
    assert!((0..border).any(|y| marked.row(y).contains(&1)));

    let film = run(
        &registry,
        "print.plate",
        &[("margin", json!(0)), ("invert", json!(true)), ("lpi", json!(75))],
        &[Some(mask(tint.clone()))],
    )
    .unwrap();
    let positive = run(
        &registry,
        "print.plate",
        &[("margin", json!(0)), ("lpi", json!(75))],
        &[Some(mask(tint))],
    )
    .unwrap();
    for (a, b) in indices(&film[0])
        .as_slice()
        .iter()
        .zip(indices(&positive[0]).as_slice())
    {
        assert_eq!(*a, 1 - *b);
    }
}

#[test]
fn dot_gain_compensation_undoes_the_simulation() {
    let registry = builtins();
    let tint = Plane::from_fn(11, 1, |x, _| x as f32 / 10.0);
    let compensated = run(
        &registry,
        "print.dot_gain",
        &[("gain", json!(18))],
        &[Some(mask(tint.clone()))],
    )
    .unwrap();
    let printed = run(
        &registry,
        "print.dot_gain",
        &[("gain", json!(18)), ("direction", json!("simulate"))],
        &[Some(compensated[0].clone())],
    )
    .unwrap();
    for (a, b) in mask_of(&printed[0]).as_slice().iter().zip(tint.as_slice()) {
        assert!((a - b).abs() < 1e-4, "{a} {b}");
    }
    let half = run(
        &registry,
        "print.dot_gain",
        &[("gain", json!(18)), ("direction", json!("simulate"))],
        &[Some(mask(Plane::new(1, 1, 0.5)))],
    )
    .unwrap();
    assert!((mask_of(&half[0]).get(0, 0) - 0.68).abs() < 1e-3);

    let curve = run(
        &registry,
        "print.dot_gain",
        &[
            ("model", json!("curve")),
            ("curve", json!([[0, 0], [0.5, 0.7], [1, 1]])),
        ],
        &[Some(mask(Plane::new(1, 1, 0.7)))],
    )
    .unwrap();
    assert!((mask_of(&curve[0]).get(0, 0) - 0.5).abs() < 1e-3);
}

#[test]
fn mosaic_gives_a_pattern_in_the_range_and_a_chart() {
    let registry = builtins();
    let out = run(
        &registry,
        "print.mosaic",
        &[
            ("range", json!("hama-midi")),
            ("columns", json!(20)),
            ("cell", json!(10)),
        ],
        &[Some(chart(80, 60)), None],
    )
    .unwrap();
    let Value::Indexed { image, scale } = &out[0] else {
        panic!("not indexed")
    };
    assert_eq!((image.width(), image.height(), *scale), (20, 15, 4));
    assert!(image.palette().len() > 50);
    let picture = out[1].as_image().unwrap();
    assert!(picture.width() >= 201 && picture.height() > 151);

    let custom = run(
        &registry,
        "print.mosaic",
        &[
            ("range", json!("custom")),
            ("custom", json!("1,Black,#000000\n2,White,#ffffff")),
            ("columns", json!(8)),
            ("pitch", json!(8)),
        ],
        &[Some(ramp(32, 8)), None],
    )
    .unwrap();
    let pattern = indices(&custom[0]);
    assert_eq!(pattern.get(0, 0), 0);
    assert_eq!(pattern.get(7, 0), 1);
    assert!(
        run(
            &registry,
            "print.mosaic",
            &[("range", json!("custom"))],
            &[Some(ramp(8, 8)), None]
        )
        .is_err()
    );
}
