//! Gradient maps: each pixel's tone picks a colour along a gradient.

use dither_base::{CancelToken, Cancelled, Image};
use dither_color::transfer::{linear_to_srgb, linear_to_srgb_fast, srgb_to_linear};
use dither_color::{linear_to_oklab, luminance, oklab_to_linear};

use crate::pixel::{map_rgb, map_to_gray};

/// Where the colours between two gradient stops are mixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradientSpace {
    /// sRGB-encoded values, as Photoshop's gradients.
    #[default]
    Srgb,
    /// Linear light: physically even mixes, which look light in the middle.
    Linear,
    /// OKLab (Ottosson 2020): perceptually even steps without muddy middles.
    Oklab,
}

impl GradientSpace {
    pub const ALL: [GradientSpace; 3] = [GradientSpace::Srgb, GradientSpace::Linear, GradientSpace::Oklab];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::Linear => "linear",
            Self::Oklab => "oklab",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    fn to(self, rgb: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Srgb => rgb.map(linear_to_srgb),
            Self::Linear => rgb,
            Self::Oklab => linear_to_oklab(rgb),
        }
    }

    fn from(self, c: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Srgb => c.map(srgb_to_linear),
            Self::Linear => c,
            Self::Oklab => oklab_to_linear(c),
        }
    }
}

/// Steps in the gradient table.
const STEPS: usize = 1024;

/// Replaces each pixel by the colour of a gradient at its tone, the sRGB-encoded luminance, so 50 %
/// gray lands half way and a black-to-white gradient gives the image's grays back. Built once into
/// a table of linear-light colours.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientMap {
    table: Vec<[f32; 3]>,
    gray: bool,
}

impl GradientMap {
    /// From stops `(position, linear-light colour)`, in any order; positions outside `0..=1` are
    /// clamped and tones before the first or after the last stop take its colour. `reverse` runs
    /// the gradient from white to black. No stops map everything to black.
    pub fn new(stops: &[(f32, [f32; 3])], space: GradientSpace, reverse: bool) -> Self {
        let mut stops: Vec<(f32, [f32; 3])> = stops.iter().map(|(p, c)| (p.clamp(0.0, 1.0), space.to(*c))).collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gray = stops.iter().all(|(_, c)| {
            let rgb = space.from(*c);
            (rgb[0] - rgb[1]).abs() < 1e-6 && (rgb[1] - rgb[2]).abs() < 1e-6
        });
        let at = |t: f32| -> [f32; 3] {
            let Some(first) = stops.first() else {
                return [0.0; 3];
            };
            if t <= first.0 {
                return space.from(first.1);
            }
            for pair in stops.windows(2) {
                let ((a, ca), (b, cb)) = (pair[0], pair[1]);
                if t <= b {
                    let u = if b > a { (t - a) / (b - a) } else { 1.0 };
                    return space.from([0, 1, 2].map(|i| ca[i] + (cb[i] - ca[i]) * u));
                }
            }
            space.from(stops[stops.len() - 1].1)
        };
        let table = (0..=STEPS)
            .map(|i| {
                let t = i as f32 / STEPS as f32;
                at(if reverse { 1.0 - t } else { t })
            })
            .collect();
        Self { table, gray }
    }

    /// The linear-light colour at tone `t` (`0..=1`).
    pub fn color(&self, t: f32) -> [f32; 3] {
        let x = t.clamp(0.0, 1.0) * STEPS as f32;
        let i = (x as usize).min(STEPS - 1);
        let f = x - i as f32;
        let (a, b) = (self.table[i], self.table[i + 1]);
        [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * f)
    }

    /// A gray image when every stop is gray, else RGB.
    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let tone = |rgb: [f32; 3]| linear_to_srgb_fast(luminance(rgb).clamp(0.0, 1.0));
        if self.gray {
            return map_to_gray(image, cancel, |rgb| self.color(tone(rgb))[0]);
        }
        map_rgb(image, cancel, |rgb| self.color(tone(rgb)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Plane, Transfer};

    #[test]
    fn black_to_white_keeps_grays() {
        let image = Image::new(
            Layout::Gray,
            Transfer::Linear,
            vec![Plane::from_fn(256, 1, |x, _| srgb_to_linear(x as f32 / 255.0))],
        )
        .unwrap();
        for space in GradientSpace::ALL {
            let map = GradientMap::new(&[(0.0, [0.0; 3]), (1.0, [1.0; 3])], space, false);
            let out = map.apply(&image, &CancelToken::never()).unwrap();
            assert_eq!(out.layout(), Layout::Gray);
            if space == GradientSpace::Srgb {
                for (a, b) in out.planes()[0].as_slice().iter().zip(image.planes()[0].as_slice()) {
                    assert!((a - b).abs() < 1e-4, "{a} {b}");
                }
            }
        }
    }

    #[test]
    fn duotone_ends_and_reverse() {
        let (dark, light) = ([0.02, 0.0, 0.1], [1.0, 0.8, 0.3]);
        let map = GradientMap::new(&[(1.0, light), (0.0, dark)], GradientSpace::Oklab, false);
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(close(map.color(0.0), dark) && close(map.color(1.0), light));
        let reversed = GradientMap::new(&[(0.0, dark), (1.0, light)], GradientSpace::Oklab, true);
        assert!(close(reversed.color(0.0), light));
        let none = GradientMap::new(&[], GradientSpace::Srgb, false);
        assert_eq!(none.color(0.5), [0.0; 3]);
    }
}
