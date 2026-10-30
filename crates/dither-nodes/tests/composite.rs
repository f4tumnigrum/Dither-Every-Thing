//! `composite.*` and `mask.*` through `dither_nodes::testing::run`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use dither_base::{Image, Plane};
use dither_color::{Indexed, Palette, Rgb8};
use dither_graph::{Assets, Value};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, ramp, run, run_with};
use serde_json::json;

const FONT: &[u8] = include_bytes!("../../dither-algo-composite/tests/fonts/SpaceMono-Regular-latin.ttf");

fn solid(rgb: [f32; 3], w: u32, h: u32) -> Value {
    let planes = rgb.iter().map(|&v| Plane::new(w, h, v)).collect();
    Value::Image(Arc::new(image_of(planes, None).unwrap()))
}

fn image(value: &Value) -> &Image {
    value.as_image().expect("an image")
}

fn mask(value: &Value) -> &Plane<f32> {
    value.as_mask().expect("a mask")
}

fn area(mask: &Plane<f32>) -> f64 {
    mask.as_slice().iter().map(|&v| f64::from(v)).sum()
}

fn mask_value(plane: Plane<f32>) -> Value {
    Value::Mask(Arc::new(plane))
}

#[test]
fn smaller_base_resizes_a_transparent_layer_without_color_bleed() {
    let color = [vec![1.0, 0.0], vec![0.0, 0.0], vec![0.0, 1.0]]
        .into_iter()
        .map(|v| Plane::from_vec(2, 1, v).unwrap())
        .collect();
    let alpha = Plane::from_vec(2, 1, vec![1.0, 0.0]).unwrap();
    let layer = Value::Image(Arc::new(image_of(color, Some(alpha)).unwrap()));
    let out = run(
        &builtins(),
        "composite.blend",
        &[],
        &[Some(solid([0.0; 3], 1, 1)), Some(layer)],
    )
    .unwrap();
    let pixel: Vec<f32> = image(&out[0]).planes().iter().map(|p| p.get(0, 0)).collect();
    assert_eq!(pixel, [0.5, 0.0, 0.0]);
}

#[test]
fn normal_blend_at_full_and_no_opacity() {
    let r = builtins();
    let (base, layer) = (chart(32, 24), ramp(32, 24));
    let full = run(
        &r,
        "composite.blend",
        &[],
        &[Some(base.clone()), Some(layer.clone()), None],
    )
    .unwrap();
    let out = image(&full[0]);
    for c in 0..3 {
        assert_eq!(out.planes()[c], image(&layer).planes()[0]);
    }
    let none = run(
        &r,
        "composite.blend",
        &[("opacity", json!(0.0))],
        &[Some(base.clone()), Some(layer), None],
    )
    .unwrap();
    assert_eq!(image(&none[0]), image(&base));
}

#[test]
fn blend_modes_and_masks() {
    let r = builtins();
    let base = solid([0.5, 0.25, 1.0], 8, 4);
    let layer = solid([0.5, 0.5, 0.0], 8, 4);
    let expect = [
        ("multiply", [0.25, 0.125, 0.0]),
        ("screen", [0.75, 0.625, 1.0]),
        ("difference", [0.0, 0.25, 1.0]),
        ("add", [1.0, 0.75, 1.0]),
        ("darken", [0.5, 0.25, 0.0]),
    ];
    for (mode, rgb) in expect {
        let out = run(
            &r,
            "composite.blend",
            &[("mode", json!(mode))],
            &[Some(base.clone()), Some(layer.clone()), None],
        )
        .unwrap();
        let got: Vec<f32> = image(&out[0]).planes().iter().map(|p| p.get(3, 2)).collect();
        for (g, e) in got.iter().zip(rgb) {
            assert!((g - e).abs() < 1e-6, "{mode}: {got:?}");
        }
    }
    // A mask covering the left half shows the layer only there; a smaller mask is resized.
    let half = mask_value(Plane::from_fn(4, 2, |x, _| f32::from(u8::from(x < 2))));
    let out = run(
        &r,
        "composite.blend",
        &[],
        &[Some(base.clone()), Some(layer), Some(half)],
    )
    .unwrap();
    let red = &image(&out[0]).planes()[2];
    assert_eq!(red.get(0, 0), 0.0);
    assert_eq!(red.get(7, 0), 1.0);
}

#[test]
fn shapes_have_their_area() {
    // Mask nodes draw at the composition size, which `run` makes 64 × 64 when no input has a size.
    let r = builtins();
    let cases = [
        (
            vec![
                ("shape", json!("rect")),
                ("center", json!([30.3, 31.7])),
                ("size", json!([20.0, 14.5])),
                ("angle", json!(30.0)),
            ],
            290.0,
        ),
        (
            vec![
                ("shape", json!("ellipse")),
                ("center", json!([32.0, 32.0])),
                ("size", json!([40.0, 24.0])),
            ],
            std::f64::consts::PI * 20.0 * 12.0,
        ),
        (
            vec![("shape", json!("polygon")), ("points", json!("10,10 50,10 10,50"))],
            800.0,
        ),
        (
            vec![
                ("shape", json!("path")),
                ("path", json!("M10 10 h40 v40 h-40 z M20 20 v20 h20 v-20 z")),
            ],
            1200.0,
        ),
    ];
    for (params, expected) in cases {
        let out = run(&r, "mask.shape", &params, &[]).unwrap();
        let got = area(mask(&out[0]));
        assert!((got - expected).abs() < 0.1, "{params:?}: {got}");
    }
    let inverted = run(&r, "mask.shape", &[("invert", json!(true))], &[]).unwrap();
    assert!((area(mask(&inverted[0])) - (64.0 * 64.0 - 32.0 * 32.0)).abs() < 1e-3);
    assert!(
        run(
            &r,
            "mask.shape",
            &[("shape", json!("path")), ("path", json!("M0 0 A 1 1"))],
            &[]
        )
        .is_err()
    );
}

#[test]
fn gradients_keys_and_brushes() {
    let r = builtins();
    let linear = run(&r, "mask.gradient", &[], &[]).unwrap();
    let g = mask(&linear[0]);
    assert!((g.get(0, 5) - 0.5 / 64.0).abs() < 1e-6);
    assert!((g.get(63, 5) - 63.5 / 64.0).abs() < 1e-6);
    let radial = run(&r, "mask.gradient", &[("kind", json!("radial"))], &[]).unwrap();
    assert!(mask(&radial[0]).get(32, 32) < 0.05);
    assert_eq!(mask(&radial[0]).get(0, 0), 1.0);

    let luma = run(&r, "mask.luma_key", &[("softness", json!(0.0))], &[Some(ramp(64, 4))]).unwrap();
    let k = mask(&luma[0]);
    assert_eq!(k.get(10, 0), 0.0);
    assert_eq!(k.get(50, 0), 1.0);

    let green = solid([0.0, 1.0, 0.0], 4, 4);
    let chroma = run(&r, "mask.chroma_key", &[], &[Some(green)]).unwrap();
    assert!(mask(&chroma[0]).as_slice().iter().all(|&v| v == 0.0));
    let red = run(&r, "mask.chroma_key", &[], &[Some(solid([1.0, 0.0, 0.0], 4, 4))]).unwrap();
    assert!(mask(&red[0]).as_slice().iter().all(|&v| v >= 1.0));

    let strokes = json!(r#"[{"points": [[10, 32], [54, 32]], "width": 10, "hardness": 1}]"#);
    let brush = run(&r, "mask.brush", &[("strokes", strokes)], &[]).unwrap();
    let expected = 44.0 * 10.0 + std::f64::consts::PI * 25.0;
    assert!((area(mask(&brush[0])) - expected).abs() < 1.5);
    assert!(run(&r, "mask.brush", &[("strokes", json!("[{}]"))], &[]).is_err());
}

#[derive(Default)]
struct Blobs(HashMap<String, Arc<[u8]>>);

impl Assets for Blobs {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        Err(format!("no image {id}"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        self.0.get(id).cloned().ok_or_else(|| format!("no asset {id}"))
    }

    fn hash(&self, _: &str) -> Option<u128> {
        None
    }
}

#[test]
fn brush_strokes_from_a_blob() {
    let r = builtins();
    let mut assets = Blobs::default();
    let text = br#"[{"points": [[32, 32]], "width": 20, "hardness": 1}]"#;
    assets.0.insert("strokes".into(), Arc::from(&text[..]));
    let out = run_with(&r, "mask.brush", &[("asset", json!("strokes"))], &[], &assets).unwrap();
    assert!((area(mask(&out[0])) - std::f64::consts::PI * 100.0).abs() < 1.0);
}

#[test]
fn combine_feather_invert_threshold() {
    let r = builtins();
    let left = mask_value(Plane::from_fn(8, 2, |x, _| f32::from(u8::from(x < 4))));
    let middle = mask_value(Plane::from_fn(8, 2, |x, _| f32::from(u8::from((2..6).contains(&x)))));
    let get = |op: &str| {
        let out = run(
            &r,
            "mask.combine",
            &[("op", json!(op))],
            &[Some(left.clone()), Some(middle.clone())],
        )
        .unwrap();
        mask(&out[0]).row(0).to_vec()
    };
    assert_eq!(get("add"), [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    assert_eq!(get("subtract"), [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(get("intersect"), [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);

    let inverted = run(&r, "mask.invert", &[], &[Some(left.clone())]).unwrap();
    assert_eq!(mask(&inverted[0]).row(0), &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);

    let soft = mask_value(Plane::from_fn(5, 1, |x, _| x as f32 / 4.0));
    let hard = run(&r, "mask.threshold", &[("level", json!(0.5))], &[Some(soft)]).unwrap();
    assert_eq!(mask(&hard[0]).row(0), &[0.0, 0.0, 1.0, 1.0, 1.0]);

    let wide = mask_value(Plane::from_fn(64, 4, |x, _| f32::from(u8::from(x < 32))));
    let feathered = run(&r, "mask.feather", &[("radius", json!(8.0))], &[Some(wide)]).unwrap();
    let row = mask(&feathered[0]).row(2);
    assert!(row[31] > 0.5 && row[31] < 1.0 && row[32] < 0.5 && row[32] > 0.0);
    assert!((row.iter().sum::<f32>() - 32.0).abs() < 0.01);
}

fn indexed(palette: &str, w: u32, h: u32, index: impl Fn(u32, u32) -> u8) -> Value {
    let palette = Palette::named(palette).unwrap();
    Value::Indexed {
        image: Arc::new(Indexed::new(Plane::from_fn(w, h, index), palette)),
        scale: 2,
    }
}

#[test]
fn select_keeps_only_the_source_colors() {
    let r = builtins();
    let a = indexed("#000,#fff", 16, 16, |x, y| ((x + y) % 2) as u8);
    let b = indexed("#ff0000,#00ff00,#000", 16, 16, |x, _| (x % 3) as u8);
    // A gradient mask, given at the composition size: it is shrunk to the results' size.
    let ramp_mask = mask_value(Plane::from_fn(32, 32, |x, _| x as f32 / 31.0));
    let out = run(
        &r,
        "composite.select",
        &[],
        &[Some(a.clone()), Some(b.clone()), Some(ramp_mask)],
    )
    .unwrap();
    let Value::Indexed { image, scale } = &out[0] else {
        panic!("not indexed")
    };
    assert_eq!((*scale, image.width(), image.height()), (2, 16, 16));
    let allowed: BTreeSet<Rgb8> = ["#000", "#fff", "#f00", "#0f0"]
        .iter()
        .map(|c| Rgb8::parse(c).unwrap())
        .collect();
    let palette: BTreeSet<Rgb8> = image.palette().colors().iter().copied().collect();
    assert_eq!(palette, allowed);
    let used: BTreeSet<Rgb8> = image
        .indices()
        .as_slice()
        .iter()
        .map(|&i| image.palette().colors()[usize::from(i)])
        .collect();
    assert!(used.is_subset(&allowed));
    // Each pixel is exactly one source's: left from a, right from b.
    let color = |v: &Value, x: u32, y: u32| match v {
        Value::Indexed { image, .. } => image.palette().colors()[usize::from(image.indices().get(x, y))],
        _ => unreachable!(),
    };
    assert_eq!(color(&out[0], 0, 0), color(&a, 0, 0));
    assert_eq!(color(&out[0], 15, 3), color(&b, 15, 3));
    for y in 0..16 {
        for x in 0..16 {
            let c = color(&out[0], x, y);
            assert!(c == color(&a, x, y) || c == color(&b, x, y));
        }
    }
    let other = indexed("#000,#fff", 8, 8, |_, _| 0);
    let half = mask_value(Plane::new(8, 8, 0.5));
    assert!(run(&r, "composite.select", &[], &[Some(a), Some(other), Some(half)]).is_err());
}

#[test]
fn text_layers_draw_from_a_font_asset() {
    let r = builtins();
    let mut assets = Blobs::default();
    assets.0.insert("font".into(), Arc::from(FONT));
    let params = [
        ("text", json!("Hi")),
        ("font", json!("font")),
        ("size", json!(32.0)),
        ("position", json!([4.0, 4.0])),
        ("color", json!("#ff0000")),
    ];
    let out = run_with(&r, "composite.text", &params, &[], &assets).unwrap();
    let text = image(&out[0]);
    assert_eq!((text.width(), text.height()), (64, 64));
    let alpha = text.alpha().unwrap();
    assert!(alpha.as_slice().iter().sum::<f32>() > 50.0);
    assert!(text.planes()[0].as_slice().iter().all(|&v| v >= 1.0));
    assert!(text.planes()[1].as_slice().iter().all(|&v| v == 0.0));
    assert!(run_with(&r, "composite.text", &[("text", json!("x"))], &[], &assets).is_err());
}
