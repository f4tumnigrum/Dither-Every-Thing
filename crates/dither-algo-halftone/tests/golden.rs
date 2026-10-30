//! Golden results: a digest of every method on fixed charts. A changed digest means a changed
//! picture, which saved projects would notice; bump the method's version or accept on purpose.
//!
//! Set `DITHER_GOLDEN_DIR` to also write each result as a PNG for looking at.

mod common;

use std::fmt::Write;

use common::*;
use dither_algo_halftone::{ALGORITHMS, Algorithm, Family, Options};
use dither_base::Plane;
use dither_color::{Indexed, Palette, Space};
use xxhash_rust::xxh3::xxh3_64;

/// The catalogue the first snapshots were taken with. Methods added later have their own
/// snapshots below, so these never change when the catalogue grows.
const FIRST: &[&str] = &[
    "nearest",
    "threshold",
    "bayer-2",
    "bayer-4",
    "bayer-8",
    "bayer-16",
    "dot-round",
    "dot-diamond",
    "dot-square",
    "dot-line",
    "blue-noise",
    "white-noise",
    "ign",
    "floyd-steinberg",
    "false-floyd-steinberg",
    "jarvis-judice-ninke",
    "stucki",
    "burkes",
    "sierra",
    "sierra-2",
    "sierra-lite",
    "atkinson",
    "fan",
    "stevenson-arce",
];

fn first() -> impl Iterator<Item = &'static Algorithm> {
    ALGORITHMS.iter().filter(|a| FIRST.contains(&a.name))
}

fn added() -> impl Iterator<Item = &'static Algorithm> {
    ALGORITHMS.iter().filter(|a| !FIRST.contains(&a.name))
}

fn options() -> Options {
    // A small blue-noise tile keeps debug test runs quick.
    Options {
        blue_noise_size: 32,
        seed: 7,
        ..Options::default()
    }
}

fn mean(plane: &Plane<f32>) -> f32 {
    plane.as_slice().iter().sum::<f32>() / plane.len() as f32
}

fn line(report: &mut String, label: &str, indexed: &Indexed, input_mean: Option<f32>, space: Space) {
    let mut counts = vec![0usize; indexed.palette().len()];
    for &i in indexed.indices().as_slice() {
        counts[usize::from(i)] += 1;
    }
    let tone = input_mean.map_or(String::new(), |m| {
        format!(" mean {m:.3}→{:.3}", mean(&tones_of(indexed, space)))
    });
    let digest = xxh3_64(indexed.indices().as_slice());
    writeln!(report, "{label:<44} {digest:016x}{tone} {counts:?}").unwrap();
}

#[test]
fn tone_methods() {
    insta::assert_snapshot!(tone_report(first()));
}

#[test]
fn color_methods() {
    insta::assert_snapshot!(color_report(first()));
}

#[test]
fn added_tone_methods() {
    insta::assert_snapshot!(tone_report(added()));
}

#[test]
fn added_color_methods() {
    insta::assert_snapshot!(color_report(added()));
}

fn tone_report(algorithms: impl Iterator<Item = &'static Algorithm>) -> String {
    let charts = [
        ("ramp", ramp(256, 32)),
        ("radial", radial(128)),
        ("zone", zone_plate(128)),
    ];
    let mut report = String::new();
    for algorithm in algorithms {
        let method = named(algorithm.name, &options());
        for (chart, input) in &charts {
            let palettes: &[(&str, Palette, Space)] = if *chart == "ramp" {
                &[
                    ("1bit", Palette::gray(2), Space::Srgb),
                    ("gray-4", Palette::gray(4), Space::Srgb),
                    // Linear-light tones of sRGB-even grays are uneven, which exercises the ramp search.
                    ("gray-4-linear", Palette::gray(4), Space::Linear),
                    ("gameboy", Palette::named("gameboy").unwrap(), Space::Oklab),
                ]
            } else {
                &[("1bit", Palette::gray(2), Space::Srgb)]
            };
            for (name, palette, space) in palettes {
                let out = tone(input, palette, *space, &method);
                let label = format!("{}/{chart}/{name}", algorithm.name);
                keep(&label.replace('/', "-"), &out, 2);
                line(&mut report, &label, &out, Some(mean(input)), *space);
            }
        }
    }
    report
}

fn color_report(algorithms: impl Iterator<Item = &'static Algorithm>) -> String {
    let mut report = String::new();
    let palettes = [
        ("pico-8", Palette::named("pico-8").unwrap()),
        ("cga-1", Palette::named("cga-1-high").unwrap()),
    ];
    for algorithm in algorithms.filter(|a| a.family != Family::Threshold || a.name == "nearest") {
        let method = named(algorithm.name, &options());
        for space in Space::ALL {
            let input = hues(192, 64, space);
            for (name, palette) in &palettes {
                let out = color(&input, palette, space, &method);
                let label = format!("{}/hues/{name}/{}", algorithm.name, space.name());
                keep(&label.replace('/', "-"), &out, 2);
                line(&mut report, &label, &out, None, space);
            }
        }
    }
    report
}

/// Methods outside the catalogue: modulated and custom-kernel diffusion, channels, inks, patterns,
/// mixing over other maps, and the temporal methods on a second frame.
#[test]
fn extra_methods() {
    use dither_algo_halftone::{
        ChannelModel, Channels, Diffusion, Kernel, Map, Mask, Matrix, Method, Mix, Mixing, Modulation, Patterns,
        Quantize, Stability, ToneRamp, blue_noise, channels, hysteresis, inks, mix, pattern, stable_diffusion,
    };
    use dither_base::CancelToken;
    use dither_color::{Nearest, Rgb8};

    let never = CancelToken::never();
    let mut report = String::new();
    let chart = radial(128);
    let gray2 = Palette::gray(2);
    let ramp2 = ToneRamp::new(&gray2, Space::Srgb);
    let floyd = Kernel::by_name("floyd-steinberg").unwrap();
    let tone_q = Quantize::Tone {
        input: &chart,
        ramp: &ramp2,
    };
    let modulated = [
        (
            "diffusion+blue-noise",
            Modulation::Map {
                map: Mask::Map(Map::Matrix(blue_noise(32, 7))),
                amount: 0.5,
            },
        ),
        (
            "diffusion+white-noise",
            Modulation::Map {
                map: Mask::Map(Map::WhiteNoise { seed: 7, frame: 0 }),
                amount: 0.5,
            },
        ),
        ("diffusion+edges", Modulation::EdgeEnhance { amount: 1.0 }),
    ];
    for (name, modulation) in modulated {
        let method = Method::Diffusion(Diffusion {
            modulation,
            ..Diffusion::new(floyd)
        });
        let out = dither_algo_halftone::dither(tone_q, &method, [0, 0], &never).unwrap();
        line(
            &mut report,
            &format!("{name}/radial/1bit"),
            &Indexed::new(out, gray2.clone()),
            Some(mean(&chart)),
            Space::Srgb,
        );
    }
    let custom = Kernel::parse("custom", "- - * 8 4\n2 4 8 4 2\n1 2 4 2 1\n/42").unwrap();
    let out =
        dither_algo_halftone::dither(tone_q, &Method::Diffusion(Diffusion::new(&custom)), [0, 0], &never).unwrap();
    line(
        &mut report,
        "custom-kernel/radial/1bit",
        &Indexed::new(out, gray2.clone()),
        Some(mean(&chart)),
        Space::Srgb,
    );

    let hue = hues(192, 64, Space::Srgb);
    let rgb = [&hue[0], &hue[1], &hue[2]];
    for (name, model, levels, method) in [
        (
            "channels/rgb-333/bayer-4",
            ChannelModel::Rgb,
            [3, 3, 3],
            named("bayer-4", &options()),
        ),
        (
            "channels/cmy-222/floyd-steinberg",
            ChannelModel::Cmy,
            [2, 2, 2],
            named("floyd-steinberg", &options()),
        ),
    ] {
        let c = Channels { model, levels, method };
        let out = channels(rgb, &c, [0, 0], &never).unwrap();
        line(
            &mut report,
            &format!("{name}/hues"),
            &Indexed::new(out, c.palette(Space::Srgb)),
            None,
            Space::Srgb,
        );
    }
    let ramp_chart = ramp(256, 32);
    let duotone = inks(
        Rgb8::new(244, 241, 234),
        &[Rgb8::new(29, 53, 87), Rgb8::new(230, 57, 70)],
        true,
    );
    let duo_ramp = ToneRamp::new(&duotone, Space::Srgb);
    let out = dither_algo_halftone::dither(
        Quantize::Tone {
            input: &ramp_chart,
            ramp: &duo_ramp,
        },
        &named("blue-noise", &options()),
        [0, 0],
        &never,
    )
    .unwrap();
    line(
        &mut report,
        "duotone/ramp/blue-noise",
        &Indexed::new(out, duotone),
        Some(mean(&ramp_chart)),
        Space::Srgb,
    );

    let patterns = Patterns::from_matrix(&Matrix::bayer(2), 17);
    for (name, feedback) in [
        ("nearest", named("nearest", &options())),
        ("floyd-steinberg", named("floyd-steinberg", &options())),
    ] {
        let out = pattern(&chart, &patterns, &ramp2, &feedback, &never).unwrap();
        line(
            &mut report,
            &format!("pattern/bayer-4/{name}/radial/1bit"),
            &Indexed::new(out, gray2.clone()),
            Some(mean(&chart)),
            Space::Srgb,
        );
    }

    let pico = Palette::named("pico-8").unwrap();
    let nearest = Nearest::new(&pico, Space::Linear);
    let linear = hues(192, 64, Space::Linear);
    let color_q = Quantize::Color {
        input: [&linear[0], &linear[1], &linear[2]],
        nearest: &nearest,
    };
    for (name, mask) in [
        ("blue-noise", Mask::Map(Map::Matrix(blue_noise(16, 7)))),
        ("r2", Mask::R2 { frame: 0 }),
    ] {
        let m = Mix {
            mixing: Mixing::Yliluoma2,
            mask,
            size: 64,
        };
        let out = mix(color_q, &m, [0, 0], &never).unwrap();
        line(
            &mut report,
            &format!("yliluoma-2/{name}/hues/pico-8/linear"),
            &Indexed::new(out, pico.clone()),
            None,
            Space::Linear,
        );
    }

    // A second frame: the chart a little brighter, against the first frame's result.
    let next = chart.map(|v| (v + 0.01).min(1.0));
    let next_q = Quantize::Tone {
        input: &next,
        ramp: &ramp2,
    };
    for name in ["bayer-8", "floyd-steinberg"] {
        let method = named(name, &options());
        let first = dither_algo_halftone::dither(tone_q, &method, [0, 0], &never).unwrap();
        let out = hysteresis(next_q, &method, Some(&first), 0.25, [0, 0], &never).unwrap();
        line(
            &mut report,
            &format!("hysteresis/{name}/radial/1bit"),
            &Indexed::new(out, gray2.clone()),
            Some(mean(&next)),
            Space::Srgb,
        );
    }
    let mut state = Stability::default();
    let d = Diffusion::new(floyd);
    stable_diffusion(tone_q, &d, 0.005, &mut state, &never).unwrap();
    let out = stable_diffusion(next_q, &d, 0.005, &mut state, &never).unwrap();
    line(
        &mut report,
        "stable-diffusion/radial/1bit",
        &Indexed::new(out, gray2.clone()),
        Some(mean(&next)),
        Space::Srgb,
    );
    insta::assert_snapshot!(report);
}
