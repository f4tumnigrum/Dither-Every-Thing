//! Brush strokes: polylines painted with a round brush of some width and hardness.
//!
//! Strokes are kept as vectors (points in output pixels with optional pressure), so the same
//! strokes render at any resolution. Each pixel's coverage comes from its distance to the stroke's
//! centre line, which makes the result independent of how the points are spaced.

use dither_base::{CancelToken, Plane};

use crate::{Error, smoothstep};

/// One stroke of a round brush.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// The centre line, in output pixels: `[x, y]` or `[x, y, pressure]` with pressure `0..=1`
    /// scaling the width at that point.
    pub points: Vec<[f32; 3]>,
    /// The brush diameter at full pressure, in output pixels.
    pub width: f32,
    /// 1 for a crisp edge (antialiased over one pixel), 0 for a brush that fades from its centre.
    pub hardness: f32,
    /// How much the stroke paints, `0..=1`.
    pub opacity: f32,
    /// Takes paint away instead of adding it.
    pub erase: bool,
}

impl Default for Stroke {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            width: 8.0,
            hardness: 0.8,
            opacity: 1.0,
            erase: false,
        }
    }
}

/// The distance from `p` to the segment `a → b` and where along it the nearest point lies.
#[inline]
fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length2 = dx * dx + dy * dy;
    let t = if length2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a[0] + dx * t - p[0], a[1] + dy * t - p[1]);
    ((x * x + y * y).sqrt(), t)
}

/// How much a brush of `radius` and `hardness` covers a pixel centred `d` from its centre line.
#[inline]
fn profile(d: f32, radius: f32, hardness: f32) -> f32 {
    // Hard edges fade over one pixel around the radius, so a crisp stroke has the area it
    // should; softer brushes fade from `hardness × radius` out to the radius plus that pixel.
    let outer = radius + 0.5;
    let inner = (hardness.clamp(0.0, 1.0) * radius - 0.5).min(outer - 1.0);
    if d <= inner {
        1.0
    } else if hardness >= 1.0 {
        (outer - d).clamp(0.0, 1.0)
    } else {
        1.0 - smoothstep(inner, outer, d)
    }
}

/// Paints `strokes` in order onto a `width × height` mask that starts empty. Each stroke covers
/// as the most it covers along its length (overlapping parts of one stroke do not build up), then
/// adds to the mask (`m + s − ms`) or, erasing, takes away from it (`m(1 − s)`).
pub fn stroke_mask(strokes: &[Stroke], width: u32, height: u32, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let mut mask = Plane::new(width, height, 0.0f32);
    let mut paint = Plane::new(width, height, 0.0f32);
    for stroke in strokes {
        cancel.check()?;
        let opacity = stroke.opacity.clamp(0.0, 1.0);
        let finite = stroke.points.iter().all(|p| p.iter().all(|v| v.is_finite()));
        if stroke.points.is_empty() || opacity <= 0.0 || stroke.width <= 0.0 || !finite {
            continue;
        }
        let radius = |p: [f32; 3]| 0.5 * stroke.width * p[2].clamp(0.0, 1.0);
        paint.as_mut_slice().fill(0.0);
        let mut touched: Option<[u32; 4]> = None;
        let segments: Vec<([f32; 3], [f32; 3])> = if stroke.points.len() == 1 {
            vec![(stroke.points[0], stroke.points[0])]
        } else {
            stroke.points.windows(2).map(|w| (w[0], w[1])).collect()
        };
        for (a, b) in segments {
            let reach = radius(a).max(radius(b)) + 1.0;
            let x0 = (a[0].min(b[0]) - reach).floor().max(0.0) as u32;
            let y0 = (a[1].min(b[1]) - reach).floor().max(0.0) as u32;
            let x1 = ((a[0].max(b[0]) + reach).ceil().max(0.0) as u32).min(width);
            let y1 = ((a[1].max(b[1]) + reach).ceil().max(0.0) as u32).min(height);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            touched = Some(match touched {
                None => [x0, y0, x1, y1],
                Some([a0, b0, a1, b1]) => [a0.min(x0), b0.min(y0), a1.max(x1), b1.max(y1)],
            });
            for y in y0..y1 {
                let row = paint.row_mut(y);
                for (x, cell) in row.iter_mut().enumerate().take(x1 as usize).skip(x0 as usize) {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let (d, t) = segment_distance(p, [a[0], a[1]], [b[0], b[1]]);
                    let r = radius(a) + (radius(b) - radius(a)) * t;
                    let c = profile(d, r, stroke.hardness);
                    if c > *cell {
                        *cell = c;
                    }
                }
            }
        }
        let Some([x0, y0, x1, y1]) = touched else {
            continue;
        };
        for y in y0..y1 {
            let source = &paint.row(y)[x0 as usize..x1 as usize];
            let target = &mut mask.row_mut(y)[x0 as usize..x1 as usize];
            for (m, &s) in target.iter_mut().zip(source) {
                let s = s * opacity;
                *m = if stroke.erase { *m * (1.0 - s) } else { *m + s - *m * s };
            }
        }
    }
    Ok(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(m: &Plane<f32>) -> f64 {
        m.as_slice().iter().map(|&v| f64::from(v)).sum()
    }

    #[test]
    fn a_hard_stroke_is_a_capsule() {
        let stroke = Stroke {
            points: vec![[20.0, 30.0, 1.0], [70.0, 30.0, 1.0]],
            width: 10.0,
            hardness: 1.0,
            ..Stroke::default()
        };
        let m = stroke_mask(&[stroke], 100, 60, &CancelToken::never()).unwrap();
        // A 50 × 10 rectangle and two half discs of radius 5.
        let expected = 500.0 + std::f64::consts::PI * 25.0;
        assert!((area(&m) - expected).abs() < 1.5, "{}", area(&m));
        assert_eq!(m.get(45, 30), 1.0);
        assert_eq!(m.get(45, 40), 0.0);
    }

    #[test]
    fn dense_and_sparse_points_paint_the_same() {
        let sparse = Stroke {
            points: vec![[10.0, 10.0, 1.0], [50.0, 40.0, 1.0]],
            width: 6.0,
            hardness: 0.5,
            ..Stroke::default()
        };
        let dense = Stroke {
            points: (0..=40)
                .map(|i| {
                    let t = i as f32 / 40.0;
                    [10.0 + 40.0 * t, 10.0 + 30.0 * t, 1.0]
                })
                .collect(),
            ..sparse.clone()
        };
        let never = CancelToken::never();
        let a = stroke_mask(&[sparse], 64, 64, &never).unwrap();
        let b = stroke_mask(&[dense], 64, 64, &never).unwrap();
        let worst = a
            .as_slice()
            .iter()
            .zip(b.as_slice())
            .fold(0f32, |w, (a, b)| w.max((a - b).abs()));
        assert!(worst < 1e-4, "{worst}");
    }

    #[test]
    fn erasing_and_pressure() {
        let never = CancelToken::never();
        let paint = Stroke {
            points: vec![[0.0, 16.0, 1.0], [64.0, 16.0, 1.0]],
            width: 20.0,
            hardness: 1.0,
            ..Stroke::default()
        };
        let erase = Stroke {
            points: vec![[32.0, 0.0, 1.0], [32.0, 32.0, 1.0]],
            width: 8.0,
            hardness: 1.0,
            erase: true,
            ..Stroke::default()
        };
        let m = stroke_mask(&[paint, erase], 64, 32, &never).unwrap();
        assert_eq!(m.get(10, 16), 1.0);
        assert_eq!(m.get(32, 16), 0.0);
        // Pressure tapers the stroke from nothing to full width.
        let taper = Stroke {
            points: vec![[0.0, 16.0, 0.0], [64.0, 16.0, 1.0]],
            width: 20.0,
            hardness: 1.0,
            ..Stroke::default()
        };
        let m = stroke_mask(&[taper], 64, 32, &never).unwrap();
        assert!(m.get(4, 22) < m.get(60, 22));
        // A single point is a dab.
        let dab = Stroke {
            points: vec![[16.0, 16.0, 1.0]],
            width: 10.0,
            hardness: 1.0,
            ..Stroke::default()
        };
        let m = stroke_mask(&[dab], 32, 32, &never).unwrap();
        assert!((area(&m) - std::f64::consts::PI * 25.0).abs() < 1.0);
    }
}
