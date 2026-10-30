//! A separable Gaussian blur with an optional bright pass, for bloom, halation and ink bleed.
//! `shaders/blur.wgsl`; an effect that glows runs it twice, along x and then along y.

use dither_base::{CancelToken, Cancelled};

use crate::pixel::{Px, Rgba, pass};

crate::choice! {
    /// Which way a blur pass runs.
    pub enum Axis as "AXIS" {
        X = "x",
        Y = "y",
    }
}

crate::uniform! {
    /// One pass of the blur.
    pub struct Blur as "BlurParams" {
        /// Taps on each side; the Gaussian's σ is `radius / 2.5`, so the kernel ends at 2.5σ.
        pub radius: f32,
        /// When above 0, only light above it is blurred: `max(v − threshold, 0)`.
        pub threshold: f32,
        pub axis: Axis,
    }
}

impl Blur {
    /// The weight of tap `i`, before normalizing. The shader computes the same expression.
    #[inline]
    fn weight(k: f32, i: i32) -> f32 {
        libm::expf(k * (i * i) as f32)
    }

    fn taps(self) -> i32 {
        if self.radius > 0.0 {
            libm::ceilf(self.radius) as i32
        } else {
            0
        }
    }
}

/// One blur pass over all four channels.
pub fn blur(src: &Rgba, p: &Blur, cancel: &CancelToken) -> Result<Rgba, Cancelled> {
    let taps = p.taps();
    let sigma = (p.radius / 2.5).max(1e-3);
    let k = -0.5 / (sigma * sigma);
    let weights: Vec<f32> = (-taps..=taps).map(|i| Blur::weight(k, i)).collect();
    let bright = |v: Px| {
        if p.threshold > 0.0 {
            v.map(|c| (c - p.threshold).max(0.0))
        } else {
            v
        }
    };
    let step = match p.axis {
        Axis::X => [1, 0],
        Axis::Y => [0, 1],
    };
    pass(src.width(), src.height(), cancel, |x, y| {
        let mut sum = [0.0f32; 4];
        let mut total = 0.0f32;
        for (i, &w) in (-taps..=taps).zip(&weights) {
            let v = bright(src.load(x as i32 + i * step[0], y as i32 + i * step[1]));
            for c in 0..4 {
                sum[c] += w * v[c];
            }
            total += w;
        }
        sum.map(|s| s / total)
    })
}

/// Both passes, x then y.
pub fn blur2(src: &Rgba, radius: f32, threshold: f32, cancel: &CancelToken) -> Result<Rgba, Cancelled> {
    let x = blur(
        src,
        &Blur {
            radius,
            threshold,
            axis: Axis::X,
        },
        cancel,
    )?;
    blur(
        &x,
        &Blur {
            radius,
            threshold: 0.0,
            axis: Axis::Y,
        },
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use dither_base::{Image, Layout, Plane, Transfer};

    use super::*;

    fn spot() -> Rgba {
        let plane = Plane::from_fn(15, 9, |x, y| if (x, y) == (7, 4) { 1.0 } else { 0.0 });
        Rgba::from_image(&Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap())
    }

    #[test]
    fn radius_zero_copies() {
        let src = spot();
        assert_eq!(blur2(&src, 0.0, 0.0, &CancelToken::never()).unwrap(), src);
    }

    #[test]
    fn keeps_energy_and_spreads_symmetrically() {
        let out = blur2(&spot(), 3.0, 0.0, &CancelToken::never()).unwrap();
        let mut total = 0.0;
        for y in 0..9 {
            for x in 0..15 {
                total += out.load(x, y)[0];
            }
        }
        assert!((total - 1.0).abs() < 1e-5, "{total}");
        assert_eq!(out.load(5, 4)[0], out.load(9, 4)[0]);
        assert!(out.load(7, 4)[0] > out.load(8, 4)[0]);
    }

    #[test]
    fn threshold_keeps_only_highlights() {
        let out = blur2(&spot(), 2.0, 0.5, &CancelToken::never()).unwrap();
        // Alpha is 1 everywhere, so it passes the threshold as 0.5.
        assert!((out.load(0, 0)[3] - 0.5).abs() < 1e-6);
        assert!(out.load(7, 4)[0] < 0.5 && out.load(7, 4)[0] > 0.0);
    }
}
