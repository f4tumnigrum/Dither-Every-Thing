//! `tone.*` through `dither_nodes::testing::run`: identity settings pass the input through, known
//! changes give known values, and masks limit the effect.

use std::sync::Arc;

use dither_algo_tone::Cube;
use dither_base::{Image, Layout, Plane};
use dither_color::transfer::{linear_to_srgb, srgb_to_linear};
use dither_graph::{Assets, PortType, Value};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, ramp, run, run_with};
use serde_json::{Value as Json, json};

const KINDS: [&str; 17] = [
    "tone.exposure",
    "tone.brightness_contrast",
    "tone.gamma",
    "tone.levels",
    "tone.curves",
    "tone.hsl",
    "tone.vibrance",
    "tone.white_balance",
    "tone.channel_mixer",
    "tone.invert",
    "tone.posterize",
    "tone.grayscale",
    "tone.gradient_map",
    "tone.lut",
    "tone.auto_levels",
    "tone.equalize",
    "tone.clahe",
];

fn out(kind: &str, params: &[(&str, Json)], inputs: &[Option<Value>]) -> Arc<Image> {
    let values = run(&builtins(), kind, params, inputs).unwrap_or_else(|e| panic!("{kind}: {e}"));
    values[0]
        .as_image()
        .unwrap_or_else(|| panic!("{kind}: not an image"))
        .clone()
}

fn as_image(value: &Value) -> &Arc<Image> {
    value.as_image().expect("an image")
}

fn max_difference(a: &Image, b: &Image) -> f32 {
    assert_eq!(a.planes().len(), b.planes().len());
    a.planes()
        .iter()
        .zip(b.planes())
        .flat_map(|(a, b)| a.as_slice().iter().zip(b.as_slice()).map(|(x, y)| (x - y).abs()))
        .fold(0.0, f32::max)
}

fn gray(width: u32, height: u32, f: impl FnMut(u32, u32) -> f32) -> Value {
    Value::Image(Arc::new(
        image_of(vec![Plane::from_fn(width, height, f)], None).unwrap(),
    ))
}

#[test]
fn every_tone_node_has_an_image_port_and_an_optional_mask() {
    let registry = builtins();
    for kind in KINDS {
        let meta = registry.latest(kind).unwrap_or_else(|| panic!("no {kind}")).meta();
        assert_eq!(meta.inputs[0].ty, PortType::Image, "{kind}");
        assert_eq!(meta.inputs[1].id, "mask", "{kind}");
        assert!(meta.inputs[1].optional && meta.inputs[1].ty == PortType::Mask, "{kind}");
        assert_eq!(meta.outputs[0].ty, PortType::Image, "{kind}");
    }
}

#[test]
fn default_settings_change_nothing() {
    let input = chart(48, 32);
    for kind in [
        "tone.exposure",
        "tone.brightness_contrast",
        "tone.gamma",
        "tone.levels",
        "tone.curves",
        "tone.hsl",
        "tone.vibrance",
        "tone.white_balance",
        "tone.channel_mixer",
        "tone.lut",
    ] {
        let result = out(kind, &[], &[Some(input.clone()), None]);
        assert_eq!(*result, **as_image(&input), "{kind}");
    }
    // A black-to-white gradient map gives the grays back, close to float precision.
    let ramp = ramp(64, 4);
    let mapped = out("tone.gradient_map", &[], &[Some(ramp.clone()), None]);
    assert!(max_difference(&mapped, as_image(&ramp)) < 1e-3);
}

#[test]
fn invert_twice_is_the_identity() {
    let input = chart(40, 24);
    for space in ["srgb", "linear"] {
        let once = out("tone.invert", &[("space", json!(space))], &[Some(input.clone()), None]);
        let twice = out(
            "tone.invert",
            &[("space", json!(space))],
            &[Some(Value::Image(once)), None],
        );
        assert!(max_difference(&twice, as_image(&input)) < 1e-5, "{space}");
    }
}

#[test]
fn exposure_and_levels_known_values() {
    let input = gray(4, 1, |x, _| 0.1 * x as f32);
    let brighter = out(
        "tone.exposure",
        &[("exposure", json!(1.0))],
        &[Some(input.clone()), None],
    );
    assert!((brighter.planes()[0].get(3, 0) - 0.6).abs() < 1e-6);

    let mid = gray(1, 1, |_, _| srgb_to_linear(0.4));
    let levels = out(
        "tone.levels",
        &[("in_black", json!(0.2)), ("in_white", json!(0.6))],
        &[Some(mid.clone()), None],
    );
    assert!((linear_to_srgb(levels.planes()[0].get(0, 0)) - 0.5).abs() < 1e-3);

    let curve = out(
        "tone.curves",
        &[("master", json!([[0.0, 0.0], [0.4, 0.7], [1.0, 1.0]]))],
        &[Some(mid), None],
    );
    assert!((linear_to_srgb(curve.planes()[0].get(0, 0)) - 0.7).abs() < 1e-3);
}

#[test]
fn colour_nodes_change_colour_as_asked() {
    let input = chart(36, 12);
    let gray = out("tone.grayscale", &[], &[Some(input.clone()), None]);
    assert_eq!(gray.layout(), Layout::Gray);

    let rotated = out("tone.hsl", &[("hue", json!(120.0))], &[Some(input.clone()), None]);
    assert!(max_difference(&rotated, as_image(&input)) > 0.1);

    let warm = out(
        "tone.white_balance",
        &[("temperature", json!(10000.0))],
        &[Some(input.clone()), None],
    );
    let mean = |image: &Image, c: usize| image.planes()[c].as_slice().iter().sum::<f32>();
    let source = as_image(&input);
    assert!(mean(&warm, 0) / mean(&warm, 2) > mean(source, 0) / mean(source, 2));

    let vivid = out(
        "tone.vibrance",
        &[("vibrance", json!(80.0))],
        &[Some(input.clone()), None],
    );
    assert!(max_difference(&vivid, source) > 0.01);

    let swapped = out(
        "tone.channel_mixer",
        &[
            ("red_from_red", json!(0.0)),
            ("red_from_blue", json!(100.0)),
            ("blue_from_blue", json!(0.0)),
            ("blue_from_red", json!(100.0)),
        ],
        &[Some(input.clone()), None],
    );
    assert!(max_difference(&swapped, source) > 0.1);
    let back = out(
        "tone.channel_mixer",
        &[
            ("red_from_red", json!(0.0)),
            ("red_from_blue", json!(100.0)),
            ("blue_from_blue", json!(0.0)),
            ("blue_from_red", json!(100.0)),
        ],
        &[Some(Value::Image(swapped)), None],
    );
    assert!(max_difference(&back, source) < 1e-4);

    let duotone = out(
        "tone.gradient_map",
        &[
            ("gradient", json!([[0.0, "#200040"], [1.0, "#ffd080"]])),
            ("interpolate", json!("oklab")),
        ],
        &[Some(ramp(32, 2)), None],
    );
    assert_eq!(duotone.layout(), Layout::Rgb);
}

#[test]
fn posterize_leaves_that_many_levels() {
    let result = out("tone.posterize", &[("levels", json!(5))], &[Some(ramp(200, 2)), None]);
    let mut values: Vec<u32> = result.planes()[0].as_slice().iter().map(|v| v.to_bits()).collect();
    values.sort_unstable();
    values.dedup();
    assert_eq!(values.len(), 5);
}

struct Luts(Vec<(&'static str, Arc<[u8]>)>);

impl Assets for Luts {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        Err(format!("{id} is not an image"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        self.0
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(_, bytes)| bytes.clone())
            .ok_or_else(|| format!("no asset {id}"))
    }

    fn hash(&self, _id: &str) -> Option<u128> {
        None
    }
}

#[test]
fn an_identity_cube_is_the_identity_under_both_interpolations() {
    let swap = {
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        text
    };
    let assets = Luts(vec![
        ("identity", Cube::identity_text(33).into_bytes().into()),
        ("swap", swap.into_bytes().into()),
        ("broken", Arc::from(&b"LUT_3D_SIZE 2\n0 0 0\n"[..])),
    ]);
    let input = chart(40, 20);
    let registry = builtins();
    for interpolation in ["tetrahedral", "trilinear"] {
        let result = run_with(
            &registry,
            "tone.lut",
            &[("lut", json!("identity")), ("interpolation", json!(interpolation))],
            &[Some(input.clone()), None],
            &assets,
        )
        .unwrap();
        assert!(
            max_difference(as_image(&result[0]), as_image(&input)) < 1e-4,
            "{interpolation}"
        );
    }
    let swapped = run_with(
        &registry,
        "tone.lut",
        &[("lut", json!("swap"))],
        &[Some(input.clone()), None],
        &assets,
    )
    .unwrap();
    let (a, b) = (as_image(&swapped[0]), as_image(&input));
    for (x, y) in a.planes()[0].as_slice().iter().zip(b.planes()[2].as_slice()) {
        assert!((x - y).abs() < 1e-4);
    }
    let broken = run_with(
        &registry,
        "tone.lut",
        &[("lut", json!("broken"))],
        &[Some(input), None],
        &assets,
    );
    assert!(broken.unwrap_err().to_string().contains("expected 8"));
}

#[test]
fn histogram_nodes_spread_the_tones() {
    // Tones crowded into the middle third.
    let narrow = gray(256, 8, |x, _| srgb_to_linear(0.35 + 0.3 * x as f32 / 255.0));
    let stretched = out(
        "tone.auto_levels",
        &[("clip_black", json!(0.0)), ("clip_white", json!(0.0))],
        &[Some(narrow.clone()), None],
    );
    let row = stretched.planes()[0].row(0);
    assert!(linear_to_srgb(row[0]) < 0.01 && linear_to_srgb(row[255]) > 0.99);

    let biased = gray(256, 8, |x, _| {
        let t = x as f32 / 255.0;
        srgb_to_linear(t * t * t)
    });
    let equalized = out("tone.equalize", &[], &[Some(biased.clone()), None]);
    let median = linear_to_srgb(equalized.planes()[0].get(128, 0));
    assert!((median - 0.5).abs() < 0.05, "{median}");

    let clahe = out(
        "tone.clahe",
        &[("clip_limit", json!(4.0))],
        &[Some(chart(96, 64)), None],
    );
    assert_eq!((clahe.width(), clahe.height()), (96, 64));
    let untouched = out("tone.clahe", &[("amount", json!(0.0))], &[Some(biased.clone()), None]);
    assert_eq!(*untouched, **as_image(&biased));
}

#[test]
fn a_mask_limits_the_effect() {
    let input = gray(16, 4, |_, _| 0.2);
    let mask = Value::Mask(Arc::new(Plane::from_fn(16, 4, |x, _| if x < 8 { 0.0 } else { 1.0 })));
    let result = out("tone.exposure", &[("exposure", json!(1.0))], &[Some(input), Some(mask)]);
    let row = result.planes()[0].row(1);
    assert_eq!(row[3], 0.2);
    assert!((row[12] - 0.4).abs() < 1e-6);

    // A mask of another size is stretched over the image; half strength mixes halfway.
    let colour = chart(24, 12);
    let half = Value::Mask(Arc::new(Plane::new(3, 3, 0.5)));
    let gray = out("tone.grayscale", &[], &[Some(colour.clone()), Some(half)]);
    let full = out("tone.grayscale", &[], &[Some(colour.clone()), None]);
    let source = as_image(&colour);
    let (r, y) = (source.planes()[0].get(5, 5), full.planes()[0].get(5, 5));
    assert!((gray.planes()[0].get(5, 5) - (r + y) / 2.0).abs() < 1e-6);
}
