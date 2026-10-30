//! Test charts and helpers shared by the integration tests. Charts use `libm` so their samples are
//! the same on every platform.

#![allow(dead_code)]

use dither_algo_halftone::{Method, Options, Quantize, ToneRamp, dither, method};
use dither_base::{CancelToken, Plane};
use dither_color::{Indexed, Nearest, Palette, Space};

/// A left-to-right ramp from black to white.
pub fn ramp(width: u32, height: u32) -> Plane<f32> {
    Plane::from_fn(width, height, |x, _| x as f32 / (width - 1) as f32)
}

/// Concentric rings whose frequency rises outwards, to show aliasing and moiré.
pub fn zone_plate(size: u32) -> Plane<f32> {
    let k = std::f32::consts::PI / size as f32;
    let c = size as f32 / 2.0;
    Plane::from_fn(size, size, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
        0.5 + 0.5 * libm::cosf(k * (dx * dx + dy * dy))
    })
}

/// A radial falloff from white at the centre, with a gray step chart along the bottom.
pub fn radial(size: u32) -> Plane<f32> {
    let c = size as f32 / 2.0;
    Plane::from_fn(size, size, |x, y| {
        if y >= size * 7 / 8 {
            return (x * 8 / size) as f32 / 7.0;
        }
        let r = libm::hypotf(x as f32 + 0.5 - c, y as f32 + 0.5 - c) / c;
        (1.0 - r).clamp(0.0, 1.0)
    })
}

/// Hue across, lightness down, as three planes of `space` coordinates.
pub fn hues(width: u32, height: u32, space: Space) -> [Plane<f32>; 3] {
    let rgb = |x: u32, y: u32| -> [f32; 3] {
        let h = x as f32 / width as f32 * 6.0;
        let v = 1.0 - y as f32 / (height - 1) as f32;
        let f = |n: f32| {
            let k = (n + h) % 6.0;
            v * (1.0 - (k.min(4.0 - k).clamp(0.0, 1.0)))
        };
        [f(5.0), f(3.0), f(1.0)].map(dither_color::transfer::srgb_to_linear)
    };
    let coords = Plane::from_fn(width, height, |x, y| space.color(rgb(x, y)));
    [0, 1, 2].map(|i| coords.map(|c| c[i]))
}

pub fn named(name: &str, options: &Options) -> Method {
    method(name, options).unwrap_or_else(|| panic!("no method {name}"))
}

pub fn tone(input: &Plane<f32>, palette: &Palette, space: Space, method: &Method) -> Indexed {
    let ramp = ToneRamp::new(palette, space);
    let out = dither(
        Quantize::Tone { input, ramp: &ramp },
        method,
        [0, 0],
        &CancelToken::never(),
    )
    .unwrap();
    Indexed::new(out, palette.clone())
}

pub fn color(input: &[Plane<f32>; 3], palette: &Palette, space: Space, method: &Method) -> Indexed {
    let nearest = Nearest::new(palette, space);
    let quantize = Quantize::Color {
        input: [&input[0], &input[1], &input[2]],
        nearest: &nearest,
    };
    Indexed::new(
        dither(quantize, method, [0, 0], &CancelToken::never()).unwrap(),
        palette.clone(),
    )
}

/// The tone of each output pixel, by its palette color, in `space`.
pub fn tones_of(indexed: &Indexed, space: Space) -> Plane<f32> {
    let tones: Vec<f32> = indexed
        .palette()
        .colors()
        .iter()
        .map(|c| space.tone(c.linear()))
        .collect();
    indexed.indices().map(|i| tones[usize::from(i)])
}

/// Writes `indexed` to `$DITHER_GOLDEN_DIR/<name>.png` when that variable is set, for looking at.
pub fn keep(name: &str, indexed: &Indexed, scale: u32) {
    if let Some(dir) = std::env::var_os("DITHER_GOLDEN_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{name}.png")),
            dither_io::encode_png(indexed, scale).unwrap(),
        )
        .unwrap();
    }
}
