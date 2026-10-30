//! Monotone curves through control points, for measured dot gain.

use crate::Error;

/// A non-decreasing curve through control points: the monotone cubic Hermite spline of Fritsch &
/// Carlson (1980), which never overshoots between points. Outside the points it holds the end
/// values.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    xs: Vec<f64>,
    ys: Vec<f64>,
    slopes: Vec<f64>,
}

impl Curve {
    /// From `[x, y]` points in any order. Points with the same x keep the first; y is made
    /// non-decreasing, as a measured tone curve must be.
    pub fn new(points: &[[f32; 2]]) -> Result<Self, Error> {
        let mut points: Vec<[f64; 2]> = points
            .iter()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .map(|p| [f64::from(p[0]), f64::from(p[1])])
            .collect();
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        points.dedup_by(|b, a| b[0].total_cmp(&a[0]).is_eq());
        if points.len() < 2 {
            return Err(Error::invalid("a curve needs two points with different x"));
        }
        let xs: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let mut ys: Vec<f64> = points.iter().map(|p| p[1]).collect();
        for i in 1..ys.len() {
            ys[i] = ys[i].max(ys[i - 1]);
        }
        let n = xs.len();
        let secants: Vec<f64> = (0..n - 1).map(|i| (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i])).collect();
        let mut slopes = vec![0.0; n];
        slopes[0] = secants[0];
        slopes[n - 1] = secants[n - 2];
        for i in 1..n - 1 {
            slopes[i] = if secants[i - 1] * secants[i] > 0.0 {
                (secants[i - 1] + secants[i]) * 0.5
            } else {
                0.0
            };
        }
        for (i, &d) in secants.iter().enumerate() {
            if d == 0.0 {
                slopes[i] = 0.0;
                slopes[i + 1] = 0.0;
                continue;
            }
            let (a, b) = (slopes[i] / d, slopes[i + 1] / d);
            let length = a * a + b * b;
            if length > 9.0 {
                let tau = 3.0 / libm::sqrt(length);
                slopes[i] = tau * a * d;
                slopes[i + 1] = tau * b * d;
            }
        }
        Ok(Self { xs, ys, slopes })
    }

    /// The identity on `0..=1`.
    pub fn identity() -> Self {
        Self::new(&[[0.0, 0.0], [1.0, 1.0]]).expect("two points")
    }

    pub fn eval(&self, x: f64) -> f64 {
        let n = self.xs.len();
        if x.is_nan() || x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }
        let i = self.xs.partition_point(|&p| p <= x) - 1;
        let h = self.xs[i + 1] - self.xs[i];
        let t = (x - self.xs[i]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * self.ys[i] + h10 * h * self.slopes[i] + h01 * self.ys[i + 1] + h11 * h * self.slopes[i + 1]
    }

    /// The smallest x in the curve's range whose value reaches `y`, by bisection; the ends where `y`
    /// lies beyond the curve.
    pub fn inverse(&self, y: f64) -> f64 {
        let n = self.xs.len();
        let (mut lo, mut hi) = (self.xs[0], self.xs[n - 1]);
        if y.is_nan() || y <= self.ys[0] {
            return lo;
        }
        if y >= self.ys[n - 1] {
            // The first point where the curve reaches its top.
            let top = self.ys.partition_point(|&v| v < self.ys[n - 1]);
            return self.xs[top];
        }
        for _ in 0..60 {
            let mid = (lo + hi) * 0.5;
            if self.eval(mid) < y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_through_its_points_and_inverts() {
        let curve = Curve::new(&[[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]]).unwrap();
        assert!((curve.eval(0.5) - 0.7).abs() < 1e-7);
        assert!((curve.eval(1.0) - 1.0).abs() < 1e-12);
        let mut last = -1.0;
        for i in 0..=100 {
            let v = curve.eval(f64::from(i) / 100.0);
            assert!(v >= last);
            last = v;
            assert!((curve.eval(curve.inverse(v)) - v).abs() < 1e-9);
        }
    }

    #[test]
    fn needs_two_points() {
        assert!(Curve::new(&[[0.5, 0.5]]).is_err());
        assert!(Curve::new(&[[0.5, 0.5], [0.5, 0.7]]).is_err());
    }
}
