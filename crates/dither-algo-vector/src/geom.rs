//! Small geometry shared by the algorithms. Square roots are IEEE-exact, so distances give the
//! same bits everywhere; nothing here calls a platform transcendental.

use dither_base::{Path, Plane};

pub(crate) type P2 = [f32; 2];

pub(crate) fn dist2(a: P2, b: P2) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy
}

pub(crate) fn dist(a: P2, b: P2) -> f32 {
    dist2(a, b).sqrt()
}

/// The distance in `f64`, for sums that must not drift with the number of terms.
pub(crate) fn dist64(a: P2, b: P2) -> f64 {
    let (dx, dy) = (f64::from(a[0]) - f64::from(b[0]), f64::from(a[1]) - f64::from(b[1]));
    (dx * dx + dy * dy).sqrt()
}

/// The distance from `p` to the segment `a..b`.
pub(crate) fn segment_distance(p: P2, a: P2, b: P2) -> f64 {
    let (ax, ay) = (f64::from(a[0]), f64::from(a[1]));
    let (dx, dy) = (f64::from(b[0]) - ax, f64::from(b[1]) - ay);
    let (px, py) = (f64::from(p[0]) - ax, f64::from(p[1]) - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        ((px * dx + py * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ey) = (px - t * dx, py - t * dy);
    (ex * ex + ey * ey).sqrt()
}

/// The drawn length of a path, closing loops.
pub(crate) fn path_length(path: &Path) -> f64 {
    let mut total: f64 = path.points.windows(2).map(|w| dist64(w[0], w[1])).sum();
    if path.closed
        && let (Some(&a), Some(&b)) = (path.points.first(), path.points.last())
    {
        total += dist64(a, b);
    }
    total
}

/// Where the pen starts drawing `path` and where it lifts.
pub(crate) fn ends(path: &Path) -> (P2, P2) {
    let first = path.points.first().copied().unwrap_or_default();
    let last = if path.closed {
        first
    } else {
        path.points.last().copied().unwrap_or_default()
    };
    (first, last)
}

/// The plane sampled between pixel centers, clamped at the edges. Pixel `(i, j)` covers
/// `i..i + 1` by `j..j + 1`, so its value sits at `(i + 0.5, j + 0.5)`.
pub(crate) fn bilinear(plane: &Plane<f32>, x: f32, y: f32) -> f32 {
    let (w, h) = (plane.width(), plane.height());
    if w == 0 || h == 0 {
        return 0.0;
    }
    let fx = (x - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (y - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (fx as u32, fy as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let top = plane.get(x0, y0) * (1.0 - tx) + plane.get(x1, y0) * tx;
    let bottom = plane.get(x0, y1) * (1.0 - tx) + plane.get(x1, y1) * tx;
    top * (1.0 - ty) + bottom * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_hits_pixel_centers_and_clamps() {
        let plane = Plane::from_fn(3, 2, |x, y| (x + 10 * y) as f32);
        assert!((bilinear(&plane, 1.5, 0.5) - 1.0).abs() < 1e-6);
        assert!((bilinear(&plane, 2.0, 1.0) - 6.5).abs() < 1e-6);
        assert!((bilinear(&plane, -5.0, 9.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn segment_distance_uses_the_ends_beyond_the_segment() {
        assert!((segment_distance([0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]) - 1.0).abs() < 1e-12);
        assert!((segment_distance([4.0, 4.0], [0.0, 0.0], [1.0, 0.0]) - 5.0).abs() < 1e-12);
        assert!((segment_distance([3.0, 4.0], [0.0, 0.0], [0.0, 0.0]) - 5.0).abs() < 1e-12);
    }
}
