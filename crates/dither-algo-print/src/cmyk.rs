//! CMYK separation without a profile: black generation by GCR or UCR, then a total ink limit.
//!
//! The model is the one halftone prints follow when the four screens are rotated against each
//! other: by the Demichel equations the expected reflectance of independent screens is the product
//! of each ink's Murray–Davies term, so with ideal inks red is `(1 − c)(1 − k)`, green
//! `(1 − m)(1 − k)` and blue `(1 − y)(1 − k)` in linear light. Separation inverts exactly that, so
//! the preview of the separated plates through [`PROCESS_INKS`] gives the original back wherever
//! the ink limit does not bite.

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane};

/// The usual screen angles in degrees: cyan 15°, magenta 75°, yellow 0°, black 45°.
pub const PROCESS_ANGLES: [f64; 4] = [15.0, 75.0, 0.0, 45.0];

/// Ideal process inks, printed solid on white paper, in linear light: each absorbs exactly one
/// third of the spectrum, black all of it. Real inks are dirtier; previews may pass measured ones.
pub const PROCESS_INKS: [[f32; 3]; 4] = [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 0.0, 0.0]];

/// How black replaces the grey component that cyan, magenta and yellow share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BlackGeneration {
    /// Under colour removal: black only in near-neutral colours, saturated colours keep their CMY.
    Ucr,
    /// Grey component replacement: black replaces the grey component of every colour.
    #[default]
    Gcr,
}

impl BlackGeneration {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ucr => "ucr",
            Self::Gcr => "gcr",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Ucr, Self::Gcr].into_iter().find(|b| b.name() == name)
    }
}

/// Settings of a CMYK separation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Separation {
    pub black: BlackGeneration,
    /// How much of the grey component black takes, `0..=1`.
    pub amount: f32,
    /// Black starts where the grey component passes this, `0..1`, and reaches `amount` at black.
    pub start: f32,
    /// The most ink a pixel may carry, as a sum of the four coverages: `3.0` is 300%.
    pub ink_limit: f32,
}

impl Default for Separation {
    fn default() -> Self {
        Self {
            black: BlackGeneration::Gcr,
            amount: 0.8,
            start: 0.2,
            ink_limit: 3.0,
        }
    }
}

/// Below this, `1 − k` counts as no light left for cyan, magenta and yellow to shape.
const EPSILON: f32 = 1e-6;

impl Separation {
    /// The coverages `[c, m, y, k]` of a linear-light colour, each `0..=1`.
    pub fn separate(&self, rgb: [f32; 3]) -> [f32; 4] {
        let [r, g, b] = rgb.map(|v| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) });
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let grey = 1.0 - max;
        let start = self.start.clamp(0.0, 0.99);
        // `ramp <= grey`, so black never exceeds the grey component and CMY stay non-negative.
        let ramp = ((grey - start) / (1.0 - start)).max(0.0);
        let neutral = match self.black {
            BlackGeneration::Gcr => 1.0,
            BlackGeneration::Ucr if max > 0.0 => min / max,
            BlackGeneration::Ucr => 1.0,
        };
        let mut k = (self.amount.clamp(0.0, 1.0) * ramp * neutral).min(grey);
        let cmy = |k: f32| {
            let light = 1.0 - k;
            if light < EPSILON {
                [0.0; 3]
            } else {
                [r, g, b].map(|v| (1.0 - v / light).clamp(0.0, 1.0))
            }
        };
        let mut inks = cmy(k);
        let limit = self.ink_limit.clamp(1.0, 4.0);
        if k + inks.iter().sum::<f32>() > limit {
            // With t = 1 − k the total is 4 − t − (r + g + b)/t, which stays under the limit for
            // t ≤ t₋, the smaller root of t² − (4 − L)t + (r + g + b) = 0: more black, the same
            // colour. Past the grey component (t < max) the colour cannot hold, and CMY scale down.
            let sum = r + g + b;
            let p = 4.0 - limit;
            let disc = (p * p - 4.0 * sum).max(0.0);
            let t = (p - disc.sqrt()) * 0.5;
            if t >= max {
                k = 1.0 - t;
                inks = cmy(k);
            } else {
                k = grey;
                inks = cmy(k);
                let total: f32 = inks.iter().sum();
                if total > 0.0 && k + total > limit {
                    let scale = ((limit - k) / total).max(0.0);
                    inks = inks.map(|v| v * scale);
                }
            }
        }
        [inks[0], inks[1], inks[2], k]
    }

    /// Separates three linear-light planes into cyan, magenta, yellow and black coverage planes.
    pub fn separate_planes(&self, rgb: [&Plane<f32>; 3], cancel: &CancelToken) -> Result<[Plane<f32>; 4], Cancelled> {
        let (w, h) = (rgb[0].width(), rgb[0].height());
        let width = w as usize;
        let mut packed = vec![[0.0f32; 4]; width * h as usize];
        try_for_each_band(&mut packed, width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                let (r, g, b) = (rgb[0].row(y), rgb[1].row(y), rgb[2].row(y));
                for (x, out) in row.iter_mut().enumerate() {
                    *out = self.separate([r[x], g[x], b[x]]);
                }
            }
            Ok(())
        })?;
        Ok(std::array::from_fn(|c| {
            Plane::from_vec(w, h, packed.iter().map(|p| p[c]).collect()).expect("same size")
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn primaries_separate_to_their_inks() {
        let s = Separation::default();
        assert!(close(s.separate([0.0, 1.0, 1.0]), [1.0, 0.0, 0.0, 0.0]));
        assert!(close(s.separate([1.0, 0.0, 1.0]), [0.0, 1.0, 0.0, 0.0]));
        assert!(close(s.separate([1.0, 1.0, 0.0]), [0.0, 0.0, 1.0, 0.0]));
        assert!(close(s.separate([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0, 0.0]));
        assert!(close(s.separate([0.0, 1.0, 0.0]), [1.0, 0.0, 1.0, 0.0]));
        assert!(close(s.separate([0.0, 0.0, 1.0]), [1.0, 1.0, 0.0, 0.0]));
        assert!(close(s.separate([1.0, 1.0, 1.0]), [0.0; 4]));
        // Black under a 300% limit: all black.
        assert!(close(s.separate([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn ucr_leaves_saturated_colours_alone() {
        let ucr = Separation {
            black: BlackGeneration::Ucr,
            ink_limit: 4.0,
            ..Separation::default()
        };
        let [_, _, _, k] = ucr.separate([0.3, 0.0, 0.0]);
        assert_eq!(k, 0.0);
        let [_, _, _, k] = ucr.separate([0.05, 0.05, 0.05]);
        assert!(k > 0.5, "{k}");
    }

    #[test]
    fn the_ink_limit_holds_and_keeps_the_colour() {
        let s = Separation {
            amount: 0.0,
            ink_limit: 2.4,
            ..Separation::default()
        };
        // Where the limit can hold the colour by adding black, it does.
        for rgb in [[0.02, 0.05, 0.1], [0.05, 0.04, 0.06], [0.01, 0.01, 0.01]] {
            let inks = s.separate(rgb);
            assert!(inks.iter().sum::<f32>() <= 2.4 + 1e-4, "{rgb:?} {inks:?}");
            let [c, m, y, k] = inks;
            let back = [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)];
            for (a, b) in back.iter().zip(rgb) {
                assert!((a - b).abs() < 1e-4, "{rgb:?} → {back:?}");
            }
        }
        // A dark saturated colour cannot hold under 240%: the limit still does.
        let inks = s.separate([0.1, 0.02, 0.01]);
        assert!(inks.iter().sum::<f32>() <= 2.4 + 1e-4, "{inks:?}");
    }
}
