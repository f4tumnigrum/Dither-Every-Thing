//! The arithmetic `shaders/ordered.wgsl` does, as mirrored by `dither_algo_fx::ordered`, gives the
//! same palette indices as `dither_algo_halftone::dither` for every ordered map, bit for bit.

use std::sync::Arc;

use dither_algo_fx::ordered::{Ordered, codes, matrix_texels};
use dither_algo_halftone::{Map, Matrix, Method, Quantize, Spot, ToneRamp, blue_noise, dither};
use dither_base::{CancelToken, Plane};
use dither_color::{Nearest, Palette, Space};
use proptest::prelude::*;

fn maps() -> Vec<Map> {
    vec![
        Map::Constant(32768),
        Map::Constant(1000),
        Map::Matrix(Arc::new(Matrix::bayer(3))),
        Map::Matrix(Arc::new(Matrix::clustered(6, Spot::Round))),
        Map::Matrix(blue_noise(16, 3)),
        Map::WhiteNoise { seed: 99, frame: 4 },
        Map::Ign { frame: 0 },
        Map::Ign { frame: 70 },
    ]
}

fn matrix(map: &Map) -> Option<&Matrix> {
    match map {
        Map::Matrix(m) => Some(m),
        _ => None,
    }
}

fn tones(width: u32, height: u32) -> Plane<f32> {
    Plane::from_fn(width, height, |x, y| {
        ((x * 37 + y * 101) % 1000) as f32 / 999.0 * 1.1 - 0.05
    })
}

#[test]
fn tone_path_matches_bit_for_bit() {
    let input = tones(40, 23);
    for palette in ["1bit", "gameboy", "gray-8", "#000,#444,#fff"] {
        let palette = Palette::named(palette).unwrap();
        let ramp = ToneRamp::new(&palette, Space::Srgb);
        for map in maps() {
            for origin in [[0, 0], [5, 17]] {
                let cpu = dither(
                    Quantize::Tone {
                        input: &input,
                        ramp: &ramp,
                    },
                    &Method::Ordered {
                        map: map.clone(),
                        spread: None,
                    },
                    origin,
                    &CancelToken::never(),
                )
                .unwrap();
                let gpu = Ordered::tone(&map, &ramp, origin);
                let codes = codes(&input);
                for y in 0..input.height() {
                    for x in 0..input.width() {
                        let index = gpu.tone_at(matrix(&map), codes.get(x, y), x, y);
                        assert_eq!(index, u32::from(cpu.get(x, y)), "{map:?} {origin:?} at {x},{y}");
                    }
                }
            }
        }
    }
}

#[test]
fn color_path_matches() {
    let planes: [Plane<f32>; 3] =
        [0u32, 1, 2].map(|c| Plane::from_fn(32, 20, |x, y| ((x * 13 + y * 7 + c * 31) % 64) as f32 / 63.0));
    let palette = Palette::named("pico-8").unwrap();
    for space in Space::ALL {
        let coords: [Plane<f32>; 3] = {
            let mut out = planes.clone();
            for y in 0..20 {
                for x in 0..32 {
                    let c = space.color([planes[0].get(x, y), planes[1].get(x, y), planes[2].get(x, y)]);
                    for i in 0..3 {
                        out[i].set(x, y, c[i]);
                    }
                }
            }
            out
        };
        let nearest = Nearest::new(&palette, space);
        for map in maps() {
            let cpu = dither(
                Quantize::Color {
                    input: [&coords[0], &coords[1], &coords[2]],
                    nearest: &nearest,
                },
                &Method::Ordered {
                    map: map.clone(),
                    spread: None,
                },
                [3, 1],
                &CancelToken::never(),
            )
            .unwrap();
            let gpu = Ordered::color(&map, &nearest, None, [3, 1]);
            for y in 0..20 {
                for x in 0..32 {
                    let c = [coords[0].get(x, y), coords[1].get(x, y), coords[2].get(x, y)];
                    let index = gpu.color_at(matrix(&map), nearest.coords(), c, x, y);
                    assert_eq!(index, u32::from(cpu.get(x, y)), "{space:?} {map:?} at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn matrix_texels_are_the_thresholds() {
    let bayer = Map::Matrix(Arc::new(Matrix::bayer(2)));
    let (w, h, texels) = matrix_texels(&bayer).unwrap();
    assert_eq!((w, h, texels.len()), (4, 4, 16));
    assert_eq!(texels[0], u32::from(bayer.at(0, 0)));
    assert!(matrix_texels(&Map::Ign { frame: 0 }).is_none());
}

proptest! {
    #[test]
    fn any_ramp_matches(tones_in in proptest::collection::vec(0.0f32..=1.0, 2..12), seed: u64, ox: u32, oy: u32) {
        let ramp = ToneRamp::from_tones(&tones_in);
        let input = tones(17, 9);
        let map = Map::WhiteNoise { seed, frame: 1 };
        let origin = [ox, oy];
        let cpu = dither(
            Quantize::Tone { input: &input, ramp: &ramp },
            &Method::Ordered { map: map.clone(), spread: None },
            origin,
            &CancelToken::never(),
        )
        .unwrap();
        let gpu = Ordered::tone(&map, &ramp, origin);
        let codes = codes(&input);
        for y in 0..9 {
            for x in 0..17 {
                prop_assert_eq!(gpu.tone_at(None, codes.get(x, y), x, y), u32::from(cpu.get(x, y)));
            }
        }
    }
}
