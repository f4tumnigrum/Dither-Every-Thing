//! Geometry: crop, flip, rotate, perspective, tile and offset, and the sampler they share.
//!
//! Coordinates are continuous with pixel `(x, y)` covering `x..x + 1` by `y..y + 1`, so its centre is
//! at `(x + 0.5, y + 0.5)`. Positions are `f64` so large images keep sub-pixel accuracy.

use dither_base::par::BAND_ROWS;
use dither_base::{Plane, Rect};

use crate::util::bands;

/// How a sample between pixels is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interp {
    /// The pixel the point falls in.
    Nearest,
    /// The four pixels around the point, weighted by distance.
    #[default]
    Bilinear,
    /// The sixteen pixels around the point through a Catmull–Rom cubic (Keys 1981, a = −0.5).
    Bicubic,
}

/// What lies outside the plane.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Edge {
    /// This value everywhere outside; 0 makes transparent premultiplied pixels.
    Constant(f32),
    /// The nearest border pixel.
    #[default]
    Clamp,
    /// The plane repeats.
    Wrap,
    /// The plane repeats mirrored, so neighbouring copies meet without a seam.
    Mirror,
}

impl Edge {
    /// The pixel index for `i` along a side of `n`, or `None` for a constant.
    #[inline]
    fn index(self, i: i64, n: i64) -> Option<usize> {
        if (0..n).contains(&i) {
            return Some(i as usize);
        }
        match self {
            Self::Constant(_) => None,
            Self::Clamp => Some(i.clamp(0, n - 1) as usize),
            Self::Wrap => Some(i.rem_euclid(n) as usize),
            Self::Mirror => {
                let period = 2 * n;
                let m = i.rem_euclid(period);
                Some(if m < n { m } else { period - 1 - m } as usize)
            }
        }
    }

    fn fill(self) -> f32 {
        match self {
            Self::Constant(v) => v,
            _ => 0.0,
        }
    }
}

#[inline]
fn fetch(plane: &Plane<f32>, x: i64, y: i64, edge: Edge) -> f32 {
    let (w, h) = (i64::from(plane.width()), i64::from(plane.height()));
    match (edge.index(x, w), edge.index(y, h)) {
        (Some(x), Some(y)) => plane.row(y as u32)[x],
        _ => edge.fill(),
    }
}

/// Catmull–Rom weights for the four samples around a point `t` past the second.
#[inline]
fn cubic_weights(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    ]
}

/// The value of `plane` at continuous position `(x, y)`.
pub fn sample(plane: &Plane<f32>, x: f64, y: f64, interp: Interp, edge: Edge) -> f32 {
    // Pixel centres sit at whole numbers from here on.
    let (x, y) = (x - 0.5, y - 0.5);
    match interp {
        Interp::Nearest => fetch(plane, (x + 0.5).floor() as i64, (y + 0.5).floor() as i64, edge),
        Interp::Bilinear => {
            let (x0, y0) = (x.floor(), y.floor());
            let (tx, ty) = ((x - x0) as f32, (y - y0) as f32);
            let (x0, y0) = (x0 as i64, y0 as i64);
            let top = fetch(plane, x0, y0, edge) * (1.0 - tx) + fetch(plane, x0 + 1, y0, edge) * tx;
            let bottom = fetch(plane, x0, y0 + 1, edge) * (1.0 - tx) + fetch(plane, x0 + 1, y0 + 1, edge) * tx;
            top * (1.0 - ty) + bottom * ty
        }
        Interp::Bicubic => {
            let (x0, y0) = (x.floor(), y.floor());
            let (wx, wy) = (cubic_weights((x - x0) as f32), cubic_weights((y - y0) as f32));
            let (x0, y0) = (x0 as i64, y0 as i64);
            let mut sum = 0.0f32;
            for (j, wy) in wy.iter().enumerate() {
                let mut row = 0.0f32;
                for (i, wx) in wx.iter().enumerate() {
                    row += wx * fetch(plane, x0 - 1 + i as i64, y0 - 1 + j as i64, edge);
                }
                sum += wy * row;
            }
            sum
        }
    }
}

/// A `width × height` plane whose pixel centred at `(x, y)` shows `plane` at `map(x, y)`, or the
/// edge's fill where `map` gives `None`. This is inverse mapping: every output pixel is written once.
pub fn warp(
    plane: &Plane<f32>,
    width: u32,
    height: u32,
    interp: Interp,
    edge: Edge,
    map: impl Fn(f64, f64) -> Option<(f64, f64)> + Sync + Send,
) -> Plane<f32> {
    if plane.is_empty() {
        return Plane::new(width, height, edge.fill());
    }
    let w = width as usize;
    bands(width, height, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(w).enumerate() {
            let y = (first + i) as f64 + 0.5;
            for (x, out) in row.iter_mut().enumerate() {
                *out = match map(x as f64 + 0.5, y) {
                    Some((sx, sy)) => sample(plane, sx, sy, interp, edge),
                    None => edge.fill(),
                };
            }
        }
    })
}

/// The pixels of `plane` inside `rect`, or `None` if `rect` misses the plane. Parts of `rect` outside
/// the plane are dropped.
pub fn crop(plane: &Plane<f32>, rect: Rect) -> Option<Plane<f32>> {
    let inside = plane.rect().intersect(&rect);
    (!inside.is_empty()).then(|| plane.crop(inside))
}

/// `plane` mirrored left to right and/or top to bottom.
pub fn flip(plane: &Plane<f32>, horizontal: bool, vertical: bool) -> Plane<f32> {
    let (w, h) = (plane.width(), plane.height());
    let mut out = Plane::new(w, h, 0.0f32);
    for (y, row) in out.rows_mut().enumerate() {
        let source = plane.row(if vertical { h - 1 - y as u32 } else { y as u32 });
        row.copy_from_slice(source);
        if horizontal {
            row.reverse();
        }
    }
    out
}

/// Sine and cosine of an angle in degrees, exact at multiples of 90° so quarter turns move pixels
/// exactly.
fn sin_cos(degrees: f64) -> (f64, f64) {
    let quarters = degrees / 90.0;
    if (quarters - quarters.round()).abs() < 1e-12 {
        match (quarters.round() as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    } else {
        libm::sincos(degrees.to_radians())
    }
}

/// The size of a `width × height` plane rotated by `degrees`: the same size, or when `expand` the
/// smallest that holds all of it.
pub fn rotated_size(width: u32, height: u32, degrees: f64, expand: bool) -> (u32, u32) {
    if !expand {
        return (width, height);
    }
    let (sin, cos) = sin_cos(degrees);
    let (w, h) = (f64::from(width), f64::from(height));
    let side = |v: f64| ((v - 1e-6).ceil().max(1.0)) as u32;
    (side(w * cos.abs() + h * sin.abs()), side(w * sin.abs() + h * cos.abs()))
}

/// `plane` turned counterclockwise on screen by `degrees` about its centre. The canvas keeps its
/// size or, when `expand`, grows to hold the whole result; uncovered pixels follow `edge`.
pub fn rotate(plane: &Plane<f32>, degrees: f64, interp: Interp, expand: bool, edge: Edge) -> Plane<f32> {
    let (width, height) = rotated_size(plane.width(), plane.height(), degrees, expand);
    let (sin, cos) = sin_cos(degrees);
    let (icx, icy) = (f64::from(plane.width()) / 2.0, f64::from(plane.height()) / 2.0);
    let (ocx, ocy) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    warp(plane, width, height, interp, edge, |x, y| {
        let (rx, ry) = (x - ocx, y - ocy);
        Some((cos * rx - sin * ry + icx, sin * rx + cos * ry + icy))
    })
}

/// A projective map of the plane, `(x, y) ↦ (h0 x + h1 y + h2, h3 x + h4 y + h5) / (h6 x + h7 y + h8)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    /// The map that takes each point of `from` to the matching point of `to` (Hartley and Zisserman
    /// 2003, the direct linear transform with `h8 = 1`), or `None` if three points are collinear.
    pub fn from_points(from: [[f64; 2]; 4], to: [[f64; 2]; 4]) -> Option<Self> {
        let mut m = [[0.0f64; 9]; 8];
        for (i, (&[x, y], &[u, v])) in from.iter().zip(&to).enumerate() {
            m[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -x * u, -y * u, u];
            m[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -x * v, -y * v, v];
        }
        // Gaussian elimination with partial pivoting.
        for col in 0..8 {
            let pivot = (col..8).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
            if m[pivot][col].abs() < 1e-12 {
                return None;
            }
            m.swap(col, pivot);
            let pivot_row = m[col];
            for (row, values) in m.iter_mut().enumerate() {
                if row != col {
                    let factor = values[col] / pivot_row[col];
                    for (v, p) in values.iter_mut().zip(&pivot_row).skip(col) {
                        *v -= factor * p;
                    }
                }
            }
        }
        let mut h = [0.0f64; 9];
        for (i, h) in h.iter_mut().take(8).enumerate() {
            *h = m[i][8] / m[i][i];
        }
        h[8] = 1.0;
        Some(Self(h))
    }

    /// Where `(x, y)` goes, or `None` on or behind the horizon.
    pub fn apply(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let h = &self.0;
        let w = h[6] * x + h[7] * y + h[8];
        (w > 1e-12).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
    }
}

/// A `width × height` view of `plane` through a perspective map from output positions to positions
/// in `plane`. Pixels that map outside follow `edge`.
pub fn perspective(
    plane: &Plane<f32>,
    width: u32,
    height: u32,
    to_source: &Homography,
    interp: Interp,
    edge: Edge,
) -> Plane<f32> {
    warp(plane, width, height, interp, edge, |x, y| to_source.apply(x, y))
}

/// `plane` repeated from the top left to fill `width × height`, every other copy mirrored when
/// `mirror` so copies meet without seams.
pub fn tile(plane: &Plane<f32>, width: u32, height: u32, mirror: bool) -> Plane<f32> {
    if plane.is_empty() {
        return Plane::new(width, height, 0.0);
    }
    let edge = if mirror { Edge::Mirror } else { Edge::Wrap };
    let (pw, ph) = (i64::from(plane.width()), i64::from(plane.height()));
    let columns: Vec<usize> = (0..i64::from(width))
        .map(|x| edge.index(x, pw).expect("wraps"))
        .collect();
    let w = width as usize;
    bands(width, height, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(w).enumerate() {
            let source = plane.row(edge.index((first + i) as i64, ph).expect("wraps") as u32);
            for (o, &x) in row.iter_mut().zip(&columns) {
                *o = source[x];
            }
        }
    })
}

/// `plane` moved right by `dx` and down by `dy` pixels; what comes in follows `edge` (`Wrap` brings
/// back what went out the other side).
pub fn offset(plane: &Plane<f32>, dx: i64, dy: i64, edge: Edge) -> Plane<f32> {
    if plane.is_empty() {
        return plane.clone();
    }
    let w = plane.width() as usize;
    bands(plane.width(), plane.height(), BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(w).enumerate() {
            let y = (first + i) as i64 - dy;
            for (x, o) in row.iter_mut().enumerate() {
                *o = fetch(plane, x as i64 - dx, y, edge);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testing::{in_pool, max_difference, picture};

    #[test]
    fn quarter_turns_are_exact_for_nearest() {
        let input = picture(13, 7, 3);
        let turned = rotate(&input, 90.0, Interp::Nearest, true, Edge::Constant(0.0));
        assert_eq!((turned.width(), turned.height()), (7, 13));
        // Counterclockwise: the top right corner goes to the top left.
        assert_eq!(turned.get(0, 0), input.get(12, 0));
        assert_eq!(
            rotate(&turned, -90.0, Interp::Nearest, true, Edge::Constant(0.0)),
            input
        );
        for interp in [Interp::Bilinear, Interp::Bicubic] {
            let there = rotate(&input, 270.0, interp, true, Edge::Clamp);
            assert_eq!(rotate(&there, 90.0, interp, true, Edge::Clamp), input, "{interp:?}");
        }
        let half = rotate(&input, 180.0, Interp::Nearest, false, Edge::Clamp);
        assert_eq!(half, flip(&input, true, true));
    }

    #[test]
    fn rotation_by_zero_is_identity_and_expands_otherwise() {
        let input = picture(20, 10, 1);
        assert_eq!(rotate(&input, 0.0, Interp::Bicubic, true, Edge::Clamp), input);
        assert_eq!(rotated_size(20, 10, 45.0, true), (22, 22));
        assert_eq!(rotated_size(20, 10, 45.0, false), (20, 10));
        let flat = Plane::new(16, 16, 0.5f32);
        let turned = rotate(&flat, 30.0, Interp::Bilinear, false, Edge::Clamp);
        assert!(max_difference(&turned, &flat) < 1e-6);
        let corners = rotate(&flat, 45.0, Interp::Bilinear, true, Edge::Constant(0.0));
        assert!(corners.get(0, 0) == 0.0 && (corners.get(11, 11) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn homography_maps_the_corners() {
        let from = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let to = [[1.0, 2.0], [9.0, 1.0], [12.0, 11.0], [-1.0, 8.0]];
        let h = Homography::from_points(from, to).unwrap();
        for (f, t) in from.iter().zip(&to) {
            let (x, y) = h.apply(f[0], f[1]).unwrap();
            assert!((x - t[0]).abs() < 1e-9 && (y - t[1]).abs() < 1e-9);
        }
        assert!(Homography::from_points(from, [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [3.0, 3.0]]).is_none());
        // The identity map leaves the plane alone.
        let input = picture(10, 10, 2);
        let identity = Homography::from_points(from, from).unwrap();
        let out = perspective(&input, 10, 10, &identity, Interp::Bilinear, Edge::Clamp);
        assert!(max_difference(&out, &input) < 1e-6);
    }

    #[test]
    fn flips_tiles_and_offsets() {
        let input = Plane::from_fn(3, 2, |x, y| (y * 3 + x) as f32);
        assert_eq!(flip(&input, true, false).as_slice(), &[2.0, 1.0, 0.0, 5.0, 4.0, 3.0]);
        assert_eq!(flip(&input, false, true).as_slice(), &[3.0, 4.0, 5.0, 0.0, 1.0, 2.0]);
        let tiled = tile(&input, 7, 3, false);
        assert_eq!(tiled.row(0), &[0.0, 1.0, 2.0, 0.0, 1.0, 2.0, 0.0]);
        assert_eq!(tiled.row(2), tiled.row(0));
        let mirrored = tile(&input, 7, 4, true);
        assert_eq!(mirrored.row(0), &[0.0, 1.0, 2.0, 2.0, 1.0, 0.0, 0.0]);
        assert_eq!(mirrored.row(2), mirrored.row(1));
        let moved = offset(&input, 1, 1, Edge::Wrap);
        assert_eq!(moved.as_slice(), &[5.0, 3.0, 4.0, 2.0, 0.0, 1.0]);
        assert_eq!(offset(&moved, -1, -1, Edge::Wrap), input);
        let shifted = offset(&input, 1, 0, Edge::Constant(-1.0));
        assert_eq!(shifted.row(0), &[-1.0, 0.0, 1.0]);
        assert_eq!(crop(&input, Rect::new(1, 1, 5, 5)).unwrap().as_slice(), &[4.0, 5.0]);
        assert!(crop(&input, Rect::new(3, 0, 2, 2)).is_none());
    }

    #[test]
    fn sampling_interpolates() {
        let ramp = Plane::from_fn(8, 1, |x, _| x as f32);
        // Halfway between the centres of pixels 2 and 3.
        assert!((sample(&ramp, 3.0, 0.5, Interp::Bilinear, Edge::Clamp) - 2.5).abs() < 1e-6);
        // Catmull–Rom reproduces straight lines.
        assert!((sample(&ramp, 3.25, 0.5, Interp::Bicubic, Edge::Clamp) - 2.75).abs() < 1e-5);
        assert!((sample(&ramp, 3.4, 0.5, Interp::Nearest, Edge::Clamp) - 3.0).abs() < 1e-6);
        assert!(cubic_weights(0.3).iter().sum::<f32>() - 1.0 < 1e-6);
    }

    #[test]
    fn warps_do_not_depend_on_the_thread_count() {
        let input = picture(50, 41, 6);
        let run = || {
            (
                rotate(&input, 33.0, Interp::Bicubic, true, Edge::Constant(0.0)),
                tile(&input, 120, 90, true),
                offset(&input, 7, -5, Edge::Wrap),
            )
        };
        assert_eq!(in_pool(1, run), in_pool(4, run));
    }
}
