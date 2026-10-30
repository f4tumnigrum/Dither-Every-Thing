//! `palette.*` nodes through `dither_nodes::testing::run`, and `palette.cycle` at other times.

use std::sync::Arc;

use dither_base::{CancelToken, Image, Layout, Plane, Transfer};
use dither_color::{Indexed, Palette, Rgb8};
use dither_graph::{EvalCx, NoAssets, NodeError, Params, Rational, Value};
use dither_nodes::builtins;
use dither_nodes::testing::{chart, indices, ramp, run};
use serde_json::{Value as Json, json};

fn palette(value: &Value) -> Vec<String> {
    match value {
        Value::Palette(p) => p.colors().iter().map(ToString::to_string).collect(),
        other => panic!("not a palette: {:?}", other.port_type()),
    }
}

fn palette_value(text: &str) -> Value {
    Value::Palette(Arc::new(Palette::named(text).unwrap()))
}

/// Left half one color, right half another, in linear light.
fn halves(width: u32, height: u32, left: Rgb8, right: Rgb8) -> Value {
    let (l, r) = (left.linear(), right.linear());
    let planes = (0..3)
        .map(|k| Plane::from_fn(width, height, |x, _| if x < width / 2 { l[k] } else { r[k] }))
        .collect();
    Value::Image(Arc::new(Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()))
}

#[test]
fn generate_finds_the_colors_of_an_image() {
    let registry = builtins();
    let (red, blue) = (Rgb8::new(200, 30, 40), Rgb8::new(20, 60, 220));
    let image = halves(64, 32, red, blue);
    for method in ["median-cut", "wu", "octree", "kmeans", "neuquant", "unique"] {
        let out = run(
            &registry,
            "palette.generate",
            &[("method", json!(method)), ("count", json!(2))],
            &[Some(image.clone()), None],
        )
        .unwrap();
        let mut got = palette(&out[0]);
        got.sort();
        let mut want = vec![red.to_string(), blue.to_string()];
        want.sort();
        if method == "neuquant" {
            assert_eq!(got.len(), 2);
        } else {
            assert_eq!(got, want, "{method}");
        }
    }
}

#[test]
fn generate_keeps_locked_colors_and_the_count() {
    let registry = builtins();
    for method in ["median-cut", "wu", "octree", "kmeans", "neuquant"] {
        let out = run(
            &registry,
            "palette.generate",
            &[
                ("method", json!(method)),
                ("count", json!(8)),
                ("locked", json!("#ff00ff")),
                ("seed", json!(3)),
            ],
            &[Some(chart(96, 64)), Some(palette_value("#00ff00"))],
        )
        .unwrap();
        let colors = palette(&out[0]);
        assert_eq!(colors.len(), 8, "{method}");
        assert_eq!(colors[..2], ["#00ff00", "#ff00ff"], "{method}");
    }
    let bad = run(
        &registry,
        "palette.generate",
        &[("locked", json!("#nope"))],
        &[Some(chart(8, 8)), None],
    );
    assert!(matches!(bad, Err(NodeError::Failed(_))));
}

/// 8 × 4 flat blocks of hashed colors at any size.
fn blocks(width: u32, height: u32) -> Value {
    let color = |bx: u32, by: u32, k: u32| {
        dither_color::transfer::srgb_to_linear(dither_base::hash::to_unit(dither_base::hash::coord(5, bx, by, k)))
    };
    let planes = (0..3)
        .map(|k| Plane::from_fn(width, height, |x, y| color(x * 8 / width, y * 4 / height, k)))
        .collect();
    Value::Image(Arc::new(Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()))
}

#[test]
fn generate_measures_on_a_fixed_proxy() {
    // The same picture at two sizes above the proxy side gives the same palette.
    let registry = builtins();
    for method in ["median-cut", "wu", "octree", "kmeans", "neuquant"] {
        let params = [("method", json!(method)), ("count", json!(6))];
        let small = run(&registry, "palette.generate", &params, &[Some(blocks(768, 384)), None]).unwrap();
        let large = run(&registry, "palette.generate", &params, &[Some(blocks(1536, 768)), None]).unwrap();
        assert_eq!(palette(&small[0]), palette(&large[0]), "{method}");
    }
}

#[test]
fn harmony_ramp_uniform_and_sort() {
    let registry = builtins();
    let out = run(
        &registry,
        "palette.harmony",
        &[("base", json!("#d05040")), ("scheme", json!("tetradic"))],
        &[],
    )
    .unwrap();
    let colors = palette(&out[0]);
    assert_eq!((colors.len(), colors[0].as_str()), (4, "#d05040"));
    let shaded = run(
        &registry,
        "palette.harmony",
        &[("scheme", json!("triadic")), ("shades", json!(3))],
        &[],
    )
    .unwrap();
    assert_eq!(palette(&shaded[0]).len(), 9);

    let ramp_out = run(&registry, "palette.ramp", &[("count", json!(3))], &[None]).unwrap();
    assert_eq!(palette(&ramp_out[0])[0], "#000000");
    assert_eq!(palette(&ramp_out[0])[2], "#ffffff");
    let through = run(
        &registry,
        "palette.ramp",
        &[("count", json!(5))],
        &[Some(palette_value("#f00,#00f"))],
    )
    .unwrap();
    assert_eq!(palette(&through[0]).len(), 5);
    assert_eq!(palette(&through[0])[4], "#0000ff");

    let grays = run(
        &registry,
        "palette.grays",
        &[("count", json!(3)), ("space", json!("linear"))],
        &[],
    )
    .unwrap();
    assert_eq!(palette(&grays[0]), ["#000000", "#bcbcbc", "#ffffff"]);

    let grid = run(
        &registry,
        "palette.uniform",
        &[("red", json!(8)), ("green", json!(8)), ("blue", json!(4))],
        &[],
    )
    .unwrap();
    assert_eq!(palette(&grid[0]).len(), 256);
    assert!(
        run(
            &registry,
            "palette.uniform",
            &[("red", json!(7)), ("green", json!(7)), ("blue", json!(7))],
            &[]
        )
        .is_err()
    );

    let sorted = run(
        &registry,
        "palette.sort",
        &[("by", json!("lightness")), ("reverse", json!(true))],
        &[Some(palette_value("#000,#fff,#808080"))],
    )
    .unwrap();
    assert_eq!(palette(&sorted[0]), ["#ffffff", "#808080", "#000000"]);
    assert!(matches!(
        run(&registry, "palette.sort", &[], &[None]),
        Err(NodeError::MissingInput(_))
    ));
}

#[test]
fn merge_adds_new_colors_and_drops_near_ones() {
    let registry = builtins();
    let (a, b) = (palette_value("#000,#ff0000"), palette_value("#ff0000,#fe0202,#00f"));
    let exact = run(&registry, "palette.merge", &[], &[Some(a.clone()), Some(b.clone())]).unwrap();
    assert_eq!(palette(&exact[0]), ["#000000", "#ff0000", "#fe0202", "#0000ff"]);
    let near = run(
        &registry,
        "palette.merge",
        &[("distance", json!(3.0)), ("metric", json!("ciede2000"))],
        &[Some(a), Some(b)],
    )
    .unwrap();
    assert_eq!(palette(&near[0]), ["#000000", "#ff0000", "#0000ff"]);
}

/// Runs a node at `seconds` with its defaults overridden by `params`.
fn run_at(kind: &str, params: &[(&str, Json)], inputs: &[Option<Value>], seconds: i64) -> Vec<Value> {
    let registry = builtins();
    let def = registry.latest(kind).unwrap();
    let meta = def.meta();
    let mut values = meta.defaults(&[]).values().clone();
    for (id, value) in params {
        values.insert((*id).into(), meta.param_spec(id).unwrap().check(value).unwrap());
    }
    let cancel = CancelToken::new();
    let mut cx = EvalCx::standalone(&cancel, &NoAssets);
    cx.time = Rational::from_int(seconds);
    def.eval(&mut cx, inputs, &Params::new(values)).unwrap()
}

#[test]
fn cycle_rotates_with_time() {
    let params = [
        ("palette", json!("#000,#111,#222,#333")),
        ("start", json!(1)),
        ("length", json!(3)),
        ("speed", json!(1.0)),
    ];
    let at = |t| palette(&run_at("palette.cycle", &params, &[None], t)[0]);
    assert_eq!(at(0), ["#000000", "#111111", "#222222", "#333333"]);
    assert_eq!(at(1), ["#000000", "#333333", "#111111", "#222222"]);
    assert_eq!(at(3), at(0));
    let registry = builtins();
    assert!(registry.latest("palette.cycle").unwrap().meta().caps.time_varying);
    // Half a step, blended.
    let half = run_at(
        "palette.cycle",
        &[
            ("palette", json!("#000,#fff")),
            ("speed", json!(0.5)),
            ("smooth", json!(true)),
            ("length", json!(2)),
        ],
        &[None],
        1,
    );
    let colors = palette(&half[0]);
    assert_eq!(colors[0], colors[1]);
}

#[test]
fn remap_keeps_indices_and_changes_colors() {
    let registry = builtins();
    let dithered = run(
        &registry,
        "halftone.dither",
        &[("palette", json!("gameboy")), ("algorithm", json!("bayer-4"))],
        &[Some(ramp(32, 8)), None],
    )
    .unwrap();
    let out = run(
        &registry,
        "palette.remap",
        &[],
        &[Some(dithered[0].clone()), Some(palette_value("gameboy-bgb"))],
    )
    .unwrap();
    assert_eq!(indices(&out[0]), indices(&dithered[0]));
    let Value::Indexed { image, .. } = &out[0] else {
        panic!()
    };
    assert_eq!(image.palette(), &Palette::named("gameboy-bgb").unwrap());
    assert!(registry.latest("palette.remap").unwrap().meta().caps.display_stage);
    // A shorter palette keeps the colors past its end.
    let wide = Indexed::new(
        Plane::from_vec(3, 1, vec![0, 1, 2]).unwrap(),
        Palette::named("#000,#777,#fff").unwrap(),
    );
    let input = Value::Indexed {
        image: Arc::new(wide),
        scale: 2,
    };
    let out = run(
        &registry,
        "palette.remap",
        &[("palette", json!("#f00"))],
        &[Some(input), None],
    )
    .unwrap();
    let Value::Indexed { image, scale } = &out[0] else {
        panic!()
    };
    assert_eq!(*scale, 2);
    let colors: Vec<String> = image.palette().colors().iter().map(ToString::to_string).collect();
    assert_eq!(colors, ["#ff0000", "#777777", "#ffffff"]);
}

#[test]
fn hardware_quantizes_under_each_machine() {
    let registry = builtins();
    for mode in ["zx-spectrum", "nes", "c64-hires", "c64-multicolor", "gbc", "teletext"] {
        for dither in ["none", "ordered", "diffusion"] {
            let out = run(
                &registry,
                "palette.hardware",
                &[("mode", json!(mode)), ("dither", json!(dither)), ("scale", json!(2))],
                &[Some(chart(96, 64))],
            )
            .unwrap();
            let Value::Indexed { image, scale } = &out[0] else {
                panic!()
            };
            assert_eq!((*scale, image.width(), image.height()), (2, 48, 32), "{mode}");
            let expected = match mode {
                "zx-spectrum" | "c64-hires" | "c64-multicolor" => 16,
                "nes" => 64,
                "gbc" => 32,
                _ => 8,
            };
            assert_eq!(palette(&out[1]).len(), expected, "{mode}");
            let used: std::collections::BTreeSet<u8> = image.indices().as_slice().iter().copied().collect();
            assert!(used.len() >= 4, "{mode} {dither}: {used:?}");
        }
    }
}
