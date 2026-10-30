//! A false-color ramp for showing where a measure is large.

use dither_base::{Image, Layout, Plane, Transfer};
use dither_color::transfer::srgb_to_linear;

/// The heatmap ramp, sRGB: the "inferno" colormap of Smith and van der Walt (2015, CC0) sampled at
/// 0, 0.2, … 1, from black through purple, red and orange to pale yellow. Its lightness rises
/// steadily, so brighter always means more, also in gray.
const STOPS: [[f32; 3]; 6] = [
    [0.001_462, 0.000_466, 0.013_866],
    [0.258_234, 0.038_571, 0.406_485],
    [0.578_304, 0.148_039, 0.404_411],
    [0.865_006, 0.316_822, 0.226_055],
    [0.987_622, 0.645_320, 0.039_886],
    [0.988_362, 0.998_364, 0.644_924],
];

/// The ramp color at `t` in `0..=1`, linear light.
pub fn ramp(t: f32) -> [f32; 3] {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let x = t * (STOPS.len() - 1) as f32;
    let i = (x as usize).min(STOPS.len() - 2);
    let u = x - i as f32;
    let (a, b) = (STOPS[i], STOPS[i + 1]);
    [0, 1, 2].map(|c| srgb_to_linear(a[c] + (b[c] - a[c]) * u))
}

/// `values` shown as a heatmap, `0` black and `max` (or above) pale yellow. With `max` 0 or less
/// the largest value sets the scale.
pub fn heatmap(values: &Plane<f32>, max: f32) -> Image {
    let top = if max > 0.0 {
        max
    } else {
        values.as_slice().iter().copied().fold(0.0f32, f32::max)
    };
    let scale = if top > 0.0 { 1.0 / top } else { 0.0 };
    let colors: Vec<[f32; 3]> = values.as_slice().iter().map(|&v| ramp(v * scale)).collect();
    let planes = (0..3)
        .map(|c| {
            Plane::from_vec(values.width(), values.height(), colors.iter().map(|p| p[c]).collect()).expect("same size")
        })
        .collect();
    Image::new(Layout::Rgb, Transfer::Linear, planes).expect("three planes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_brightens() {
        let lum = |t: f32| dither_color::luminance(ramp(t));
        let mut last = -1.0;
        for i in 0..=50 {
            let l = lum(i as f32 / 50.0);
            assert!(l > last, "{i}");
            last = l;
        }
        assert!(lum(0.0) < 0.01 && lum(1.0) > 0.8);
    }
}
