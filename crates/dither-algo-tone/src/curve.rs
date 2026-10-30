//! Tone curves through control points, as in a curves dialog.

use dither_base::{CancelToken, Cancelled, Image};

use crate::encoding::{Encoding, Lut1};
use crate::pixel::{for_each_rgb, map_luminance, map_samples, rgb_planes, with_color};

/// A monotone cubic through control points (Fritsch & Carlson 1980): a Hermite spline whose
/// tangents are limited so it never overshoots, so a rising set of points gives a rising curve and
/// a flat stretch stays flat. Outside the first and last point the curve holds their values, as a
/// curves dialog does when the end points move in.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    xs: Vec<f32>,
    ys: Vec<f32>,
    tangents: Vec<f32>,
}

impl Curve {
    /// The curve through `points` (`[x, y]`), in any order. Points closer than `1e-6` in x merge
    /// into the later one. No points make the identity.
    pub fn new(points: &[[f32; 2]]) -> Self {
        let mut sorted: Vec<[f32; 2]> = points
            .iter()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .copied()
            .collect();
        sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut xs: Vec<f32> = Vec::with_capacity(sorted.len());
        let mut ys: Vec<f32> = Vec::with_capacity(sorted.len());
        for [x, y] in sorted {
            if xs.last().is_some_and(|last| x - last < 1e-6) {
                *ys.last_mut().expect("as many as xs") = y;
            } else {
                xs.push(x);
                ys.push(y);
            }
        }
        if xs.is_empty() {
            return Self::identity();
        }
        let tangents = fritsch_carlson(&xs, &ys);
        Self { xs, ys, tangents }
    }

    pub fn identity() -> Self {
        Self::new(&[[0.0, 0.0], [1.0, 1.0]])
    }

    /// Whether the curve is `y = x` on `0..=1`.
    pub fn is_identity(&self) -> bool {
        let on_diagonal = self.xs.iter().zip(&self.ys).all(|(x, y)| (x - y).abs() < 1e-6);
        on_diagonal && self.xs[0] <= 1e-6 && self.xs[self.xs.len() - 1] >= 1.0 - 1e-6
    }

    pub fn eval(&self, x: f32) -> f32 {
        let n = self.xs.len();
        if n == 1 || x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }
        let k = self.xs.partition_point(|&p| p <= x) - 1;
        let h = self.xs[k + 1] - self.xs[k];
        let t = (x - self.xs[k]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * self.ys[k] + h10 * h * self.tangents[k] + h01 * self.ys[k + 1] + h11 * h * self.tangents[k + 1]
    }
}

impl Default for Curve {
    fn default() -> Self {
        Self::identity()
    }
}

/// Tangents at each point that keep the Hermite spline monotone between monotone data.
fn fritsch_carlson(xs: &[f32], ys: &[f32]) -> Vec<f32> {
    let n = xs.len();
    if n < 2 {
        return vec![0.0; n];
    }
    let secants: Vec<f32> = (0..n - 1).map(|k| (ys[k + 1] - ys[k]) / (xs[k + 1] - xs[k])).collect();
    let mut m = vec![0.0f32; n];
    m[0] = secants[0];
    m[n - 1] = secants[n - 2];
    for k in 1..n - 1 {
        let (a, b) = (secants[k - 1], secants[k]);
        m[k] = if a * b <= 0.0 { 0.0 } else { (a + b) / 2.0 };
    }
    for k in 0..n - 1 {
        let d = secants[k];
        if d == 0.0 {
            m[k] = 0.0;
            m[k + 1] = 0.0;
            continue;
        }
        let (alpha, beta) = (m[k] / d, m[k + 1] / d);
        // A tangent against the secant would overshoot; flatten it.
        if alpha < 0.0 {
            m[k] = 0.0;
        }
        if beta < 0.0 {
            m[k + 1] = 0.0;
        }
        let (alpha, beta) = (alpha.max(0.0), beta.max(0.0));
        let r = alpha * alpha + beta * beta;
        if r > 9.0 {
            let tau = 3.0 / r.sqrt();
            m[k] = tau * alpha * d;
            m[k + 1] = tau * beta * d;
        }
    }
    m
}

/// A curves adjustment: a master curve on every channel, a curve per channel, and a curve on
/// luminance. On encoded values (sRGB by default), each channel goes through its own curve, then
/// the master; the luminance curve then moves each pixel's encoded luminance and scales the colour
/// to match in linear light ([`crate::set_luminance`]), so it changes contrast without changing colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curves {
    pub master: Curve,
    pub red: Curve,
    pub green: Curve,
    pub blue: Curve,
    pub luminance: Curve,
    pub encoding: Encoding,
}

impl Curves {
    pub fn is_identity(&self) -> bool {
        [&self.master, &self.red, &self.green, &self.blue, &self.luminance]
            .iter()
            .all(|c| c.is_identity())
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let encoding = self.encoding;
        let per_channel = !(self.red.is_identity() && self.green.is_identity() && self.blue.is_identity());
        let mut out = None;
        if per_channel {
            let luts =
                [&self.red, &self.green, &self.blue].map(|c| Lut1::new(encoding, |v| self.master.eval(c.eval(v))));
            let mut planes = rgb_planes(image);
            for_each_rgb(&mut planes, cancel, |_, _, rgb| {
                [0, 1, 2].map(|c| luts[c].apply(rgb[c]))
            })?;
            out = Some(with_color(image, planes.to_vec()));
        } else if !self.master.is_identity() {
            let lut = Lut1::new(encoding, |v| self.master.eval(v));
            out = Some(map_samples(image, false, cancel, |_, v| lut.apply(v))?);
        }
        if self.luminance.is_identity() {
            return Ok(out.unwrap_or_else(|| image.clone()));
        }
        let source = out.as_ref().unwrap_or(image);
        let lut = Lut1::new(encoding, |v| self.luminance.eval(v));
        map_luminance(source, cancel, |_, _, y| lut.apply(y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Plane, Transfer};
    use proptest::prelude::*;

    #[test]
    fn two_point_identity_is_the_identity() {
        let curve = Curve::new(&[[0.0, 0.0], [1.0, 1.0]]);
        assert!(curve.is_identity());
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            assert!((curve.eval(x) - x).abs() < 1e-6, "{x}");
        }
        let image = Image::new(
            Layout::Gray,
            Transfer::Linear,
            vec![Plane::from_fn(64, 2, |x, _| x as f32 / 63.0)],
        )
        .unwrap();
        let out = Curves::default().apply(&image, &CancelToken::never()).unwrap();
        assert_eq!(out, image);
    }

    #[test]
    fn passes_through_its_points_and_holds_the_ends() {
        let points = [[0.1, 0.05], [0.4, 0.6], [0.7, 0.75], [0.9, 1.0]];
        let curve = Curve::new(&points);
        for [x, y] in points {
            assert!((curve.eval(x) - y).abs() < 1e-6);
        }
        assert_eq!(curve.eval(0.0), 0.05);
        assert_eq!(curve.eval(1.0), 1.0);
        assert!(!curve.is_identity());
    }

    #[test]
    fn flat_stretches_stay_flat() {
        let curve = Curve::new(&[[0.0, 0.0], [0.3, 0.5], [0.6, 0.5], [1.0, 1.0]]);
        for i in 0..=30 {
            let x = 0.3 + 0.3 * i as f32 / 30.0;
            assert!((curve.eval(x) - 0.5).abs() < 1e-6, "{x}");
        }
    }

    #[test]
    fn luminance_curve_keeps_hue() {
        let planes = vec![Plane::new(1, 1, 0.4), Plane::new(1, 1, 0.2), Plane::new(1, 1, 0.1)];
        let image = Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap();
        let curves = Curves {
            luminance: Curve::new(&[[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]]),
            ..Curves::default()
        };
        let out = curves.apply(&image, &CancelToken::never()).unwrap();
        let [r, g, b] = [0, 1, 2].map(|c| out.planes()[c].get(0, 0));
        assert!(r < 0.4 && (r / g - 2.0).abs() < 1e-4 && (g / b - 2.0).abs() < 1e-4);
    }

    proptest! {
        #[test]
        fn monotone_points_give_a_monotone_curve(mut ys in proptest::collection::vec(0.0f32..1.0, 2..8)) {
            ys.sort_by(f32::total_cmp);
            let n = ys.len();
            let points: Vec<[f32; 2]> = ys.iter().enumerate().map(|(i, &y)| [i as f32 / (n - 1) as f32, y]).collect();
            let curve = Curve::new(&points);
            let mut last = f32::NEG_INFINITY;
            for i in 0..=1000 {
                let v = curve.eval(i as f32 / 1000.0);
                prop_assert!(v >= last - 1e-6, "{} after {}", v, last);
                prop_assert!((-1e-6..=1.0 + 1e-6).contains(&v));
                last = v;
            }
        }
    }
}
