//! Filled shapes with exact-area antialiasing.
//!
//! Every shape becomes polygons, which a signed-area accumulation rasterizer (the method of Raph
//! Levien's font-rs, 2016) turns into the exact fraction of each pixel covered. Curves flatten so
//! that the polygon keeps the curve's area, so masks have the area of the shape they describe.
//! Feathering is a Gaussian blur of that coverage.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Plane};

use crate::{BAND, Contour, Error, blur};

/// How far flattened curves may stray from the curve, in pixels: well under what 8-bit coverage
/// can show.
pub const TOLERANCE: f32 = 0.005;

/// Coverage this close to 0 or 1 is taken as exactly that.
const SNAP: f32 = 1e-5;

/// Which points a set of contours covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FillRule {
    /// Inside where the contours wind around a point at all (SVG's default).
    #[default]
    NonZero,
    /// Inside where a ray from the point crosses an odd number of edges, so overlaps cut holes.
    EvenOdd,
}

/// A filled shape, in output pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A rectangle of `size` centred on `center`, turned by `angle` radians (clockwise on screen),
    /// with corners rounded to `radius`.
    Rect {
        center: [f32; 2],
        size: [f32; 2],
        angle: f32,
        radius: f32,
    },
    /// An ellipse with semi-axes `radii`, turned by `angle` radians.
    Ellipse {
        center: [f32; 2],
        radii: [f32; 2],
        angle: f32,
    },
    /// Polygons, such as a flattened Bézier path from [`parse_path`](crate::parse_path).
    Polygon { contours: Vec<Contour>, rule: FillRule },
}

/// The number of segments for a full turn of radius `r` within `tolerance`.
fn segments(r: f32, tolerance: f32) -> u32 {
    if r <= tolerance {
        return 8;
    }
    let step = libm::acosf(1.0 - tolerance / r);
    (std::f32::consts::PI / step).ceil().clamp(8.0, 4096.0) as u32
}

struct Frame {
    center: [f32; 2],
    sin: f32,
    cos: f32,
}

impl Frame {
    fn new(center: [f32; 2], angle: f32) -> Self {
        let (sin, cos) = libm::sincosf(angle);
        Self { center, sin, cos }
    }

    fn place(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            self.center[0] + x * self.cos - y * self.sin,
            self.center[1] + x * self.sin + y * self.cos,
        ]
    }
}

/// An elliptical arc around `centre` in the shape's frame.
struct Arc {
    centre: (f32, f32),
    radii: (f32, f32),
    start: f32,
    sweep: f32,
    steps: u32,
}

impl Arc {
    /// Pushes the arc's `steps + 1` vertices. Vertices between the ends sit out by
    /// `sqrt(θ / sin θ)`, so each chord's triangle from the centre has its sector's area and the
    /// polygon keeps the ellipse's area; the ends stay on the curve when `pin_ends`, to meet
    /// straight edges.
    fn push(&self, out: &mut Contour, frame: &Frame, pin_ends: bool) {
        let theta = self.sweep / self.steps as f32;
        let k = if theta > 0.0 {
            (theta / libm::sinf(theta)).sqrt()
        } else {
            1.0
        };
        let ((cx, cy), (rx, ry)) = (self.centre, self.radii);
        for i in 0..=self.steps {
            let (s, c) = libm::sincosf(self.start + theta * i as f32);
            let k = if pin_ends && (i == 0 || i == self.steps) {
                1.0
            } else {
                k
            };
            out.push(frame.place([cx + k * rx * c, cy + k * ry * s]));
        }
    }
}

impl Shape {
    /// The outline as polygons within `tolerance` pixels, and the rule that fills them.
    pub fn contours(&self, tolerance: f32) -> (Vec<Contour>, FillRule) {
        use std::f32::consts::{FRAC_PI_2, TAU};
        match self {
            Self::Rect {
                center,
                size,
                angle,
                radius,
            } => {
                let frame = Frame::new(*center, *angle);
                let (hx, hy) = (size[0].abs() / 2.0, size[1].abs() / 2.0);
                let r = radius.clamp(0.0, hx.min(hy));
                let mut contour = Vec::new();
                if r <= 0.0 {
                    for p in [[hx, hy], [-hx, hy], [-hx, -hy], [hx, -hy]] {
                        contour.push(frame.place(p));
                    }
                } else {
                    let steps = segments(r, tolerance).div_ceil(4).max(2);
                    let corners = [(hx - r, hy - r), (r - hx, hy - r), (r - hx, r - hy), (hx - r, r - hy)];
                    for (i, centre) in corners.into_iter().enumerate() {
                        let arc = Arc {
                            centre,
                            radii: (r, r),
                            start: FRAC_PI_2 * i as f32,
                            sweep: FRAC_PI_2,
                            steps,
                        };
                        arc.push(&mut contour, &frame, true);
                    }
                }
                (vec![contour], FillRule::NonZero)
            }
            Self::Ellipse { center, radii, angle } => {
                let frame = Frame::new(*center, *angle);
                let (rx, ry) = (radii[0].abs(), radii[1].abs());
                let steps = segments(rx.max(ry), tolerance);
                let mut contour = Vec::new();
                let arc = Arc {
                    centre: (0.0, 0.0),
                    radii: (rx, ry),
                    start: 0.0,
                    sweep: TAU,
                    steps,
                };
                arc.push(&mut contour, &frame, false);
                contour.pop();
                (vec![contour], FillRule::NonZero)
            }
            Self::Polygon { contours, rule } => (contours.clone(), *rule),
        }
    }
}

/// Adds the signed area of the segment `p0 → p1` to the accumulation rows `acc` of `stride`
/// cells each. Every x must lie in `0..=width`, so each row needs `width + 2` cells.
fn line(acc: &mut [f32], stride: usize, height: usize, p0: [f32; 2], p1: [f32; 2]) {
    #[expect(clippy::float_cmp, reason = "only an exactly horizontal edge adds no area")]
    let flat = p0[1] == p1[1];
    if flat {
        return;
    }
    let (dir, p0, p1) = if p0[1] < p1[1] { (1.0, p0, p1) } else { (-1.0, p1, p0) };
    let dxdy = (p1[0] - p0[0]) / (p1[1] - p0[1]);
    let right = (stride - 2) as f32;
    let mut x = p0[0];
    if p0[1] < 0.0 {
        x = (x - p0[1] * dxdy).clamp(0.0, right);
    }
    let first = p0[1].max(0.0) as usize;
    let last = (p1[1].ceil().max(0.0) as usize).min(height);
    for y in first..last {
        let row = &mut acc[y * stride..(y + 1) * stride];
        let dy = ((y + 1) as f32).min(p1[1]) - (y as f32).max(p0[1]);
        let next = (x + dxdy * dy).clamp(0.0, right);
        let d = dy * dir;
        let (x0, x1) = if x < next { (x, next) } else { (next, x) };
        let x0floor = x0.floor();
        let x0i = x0floor as usize;
        let x1ceil = x1.ceil();
        let x1i = x1ceil as usize;
        if x1i <= x0i + 1 {
            // Within one cell: its share right of the edge's mean x, the rest to the next cell.
            let xmf = 0.5 * (x + next) - x0floor;
            row[x0i] += d - d * xmf;
            row[x0i + 1] += d * xmf;
        } else {
            let s = (x1 - x0).recip();
            let x0f = x0 - x0floor;
            let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
            let x1f = x1 - x1ceil + 1.0;
            let am = 0.5 * s * x1f * x1f;
            row[x0i] += d * a0;
            if x1i == x0i + 2 {
                row[x0i + 1] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - x0f);
                row[x0i + 1] += d * (a1 - a0);
                for cell in &mut row[x0i + 2..x1i - 1] {
                    *cell += d * s;
                }
                let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                row[x1i - 1] += d * (1.0 - a2 - am);
            }
            row[x1i] += d * am;
        }
        x = next;
    }
}

/// Splits `p0 → p1` where it crosses `x = 0` and `x = width` and clamps the pieces into
/// `0..=width`. Area right of an edge within the image does not change when the parts of the edge
/// outside it move to its border.
fn clipped(acc: &mut [f32], stride: usize, height: usize, p0: [f32; 2], p1: [f32; 2]) {
    let width = (stride - 2) as f32;
    let mut cuts = [0.0f32, 1.0, 1.0, 1.0];
    let mut n = 1;
    let dx = p1[0] - p0[0];
    if dx != 0.0 {
        for edge in [0.0, width] {
            let t = (edge - p0[0]) / dx;
            if t > 0.0 && t < 1.0 {
                cuts[n] = t;
                n += 1;
            }
        }
    }
    cuts[n] = 1.0;
    cuts[..=n].sort_by(f32::total_cmp);
    let at = |t: f32| {
        if t >= 1.0 {
            p1
        } else {
            [p0[0] + dx * t, p0[1] + (p1[1] - p0[1]) * t]
        }
    };
    for w in cuts[..=n].windows(2) {
        let (a, b) = (at(w[0]), at(w[1]));
        let clamp = |p: [f32; 2]| [p[0].clamp(0.0, width), p[1]];
        line(acc, stride, height, clamp(a), clamp(b));
    }
}

/// The exact coverage of `contours` filled by `rule`, at `width × height`.
pub(crate) fn rasterize(
    contours: &[Contour],
    rule: FillRule,
    width: u32,
    height: u32,
    cancel: &CancelToken,
) -> Result<Plane<f32>, Error> {
    let (w, h) = (width as usize, height as usize);
    let stride = w + 2;
    let mut acc = vec![0.0f32; stride * h];
    for contour in contours {
        cancel.check()?;
        let finite = contour.iter().all(|p| p[0].is_finite() && p[1].is_finite());
        if contour.len() < 3 || !finite {
            continue;
        }
        for (i, &p0) in contour.iter().enumerate() {
            let p1 = contour[(i + 1) % contour.len()];
            clipped(&mut acc, stride, h, p0, p1);
        }
    }
    let mut out = Plane::new(width, height, 0.0f32);
    try_for_each_band(out.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(w).enumerate() {
            let cells = &acc[(first + i) * stride..][..w];
            let mut sum = 0.0f32;
            for (o, &a) in row.iter_mut().zip(cells) {
                sum += a;
                let winding = sum.abs();
                let v = match rule {
                    FillRule::NonZero => winding.min(1.0),
                    FillRule::EvenOdd => {
                        let v = winding % 2.0;
                        if v > 1.0 { 2.0 - v } else { v }
                    }
                };
                // Rounding leaves crumbs of the order of 1e-7 where edges cancel; snap them so
                // empty pixels are exactly empty and full ones exactly full.
                *o = if v < SNAP {
                    0.0
                } else if v > 1.0 - SNAP {
                    1.0
                } else {
                    v
                };
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

/// A `width × height` mask of `shape`: 1 inside, 0 outside, the covered fraction on edges. A
/// `feather` above 0 blurs the edge over about that many pixels each way (a Gaussian of standard
/// deviation `feather / 2`).
pub fn shape_mask(
    shape: &Shape,
    width: u32,
    height: u32,
    feather: f32,
    cancel: &CancelToken,
) -> Result<Plane<f32>, Error> {
    let (contours, rule) = shape.contours(TOLERANCE);
    let mask = rasterize(&contours, rule, width, height, cancel)?;
    if feather > 0.0 {
        blur::gaussian(&mask, feather / 2.0, cancel)
    } else {
        Ok(mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_path;

    fn area(mask: &Plane<f32>) -> f64 {
        mask.as_slice().iter().map(|&v| f64::from(v)).sum()
    }

    fn mask(shape: &Shape, feather: f32) -> Plane<f32> {
        shape_mask(shape, 96, 80, feather, &CancelToken::never()).unwrap()
    }

    #[test]
    fn pixel_aligned_squares_are_exact() {
        let square = Shape::Rect {
            center: [20.0, 30.0],
            size: [10.0, 6.0],
            angle: 0.0,
            radius: 0.0,
        };
        let m = mask(&square, 0.0);
        assert_eq!(area(&m), 60.0);
        assert_eq!(m.get(15, 27), 1.0);
        assert_eq!(m.get(14, 27), 0.0);
        assert_eq!(m.get(15, 26), 0.0);
        // Half a pixel off, the edge pixels are half covered.
        let half = Shape::Rect {
            center: [20.5, 30.0],
            size: [10.0, 6.0],
            angle: 0.0,
            radius: 0.0,
        };
        let m = mask(&half, 0.0);
        assert!((m.get(15, 28) - 0.5).abs() < 1e-6);
        assert!((m.get(25, 28) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn areas_match_the_shapes() {
        let cases = [
            (
                Shape::Rect {
                    center: [48.3, 40.7],
                    size: [40.0, 22.5],
                    angle: 0.4,
                    radius: 0.0,
                },
                900.0,
            ),
            (
                Shape::Rect {
                    center: [48.0, 40.0],
                    size: [40.0, 30.0],
                    angle: -0.2,
                    radius: 8.0,
                },
                1200.0 - (4.0 - std::f64::consts::PI) * 64.0,
            ),
            (
                Shape::Ellipse {
                    center: [47.2, 39.9],
                    radii: [30.0, 17.5],
                    angle: 0.7,
                },
                std::f64::consts::PI * 30.0 * 17.5,
            ),
            (
                Shape::Polygon {
                    contours: vec![vec![[10.0, 10.0], [70.3, 15.0], [30.0, 66.6]]],
                    rule: FillRule::NonZero,
                },
                0.5 * ((70.3 - 10.0) * (66.6 - 10.0) - (30.0 - 10.0) * (15.0 - 10.0)),
            ),
        ];
        for (shape, expected) in cases {
            let got = area(&mask(&shape, 0.0));
            assert!((got - expected).abs() < 0.05, "{shape:?}: {got} not {expected}");
            // Feathering moves coverage around but keeps it, away from the borders.
            let soft = area(&mask(&shape, 4.0));
            assert!((soft - expected).abs() < 0.5, "feathered {shape:?}: {soft}");
        }
    }

    #[test]
    fn bezier_circles_and_fill_rules() {
        // A circle of radius 20 from four cubics (k = 0.5523), which bulge out by up to 0.03%.
        let (c, r) = (40.0f32, 20.0f32);
        let k = 0.552_284_8 * r;
        let data = format!(
            "M{} {c} C{} {} {} {} {c} {} C{} {} {} {} {} {c} C{} {} {} {} {c} {} C{} {} {} {} {} {c} Z",
            c + r,
            c + r,
            c + k,
            c + k,
            c + r,
            c + r,
            c - k,
            c + r,
            c - r,
            c + k,
            c - r,
            c - r,
            c - k,
            c - k,
            c - r,
            c - r,
            c + k,
            c - r,
            c + r,
            c - k,
            c + r,
        );
        let contours = parse_path(&data, TOLERANCE).unwrap();
        let circle = Shape::Polygon {
            contours,
            rule: FillRule::NonZero,
        };
        let expected = std::f64::consts::PI * 400.0;
        let got = area(&mask(&circle, 0.0));
        assert!((got - expected).abs() / expected < 1e-3, "{got}");

        // Two overlapping squares drawn the same way round: nonzero fills the overlap, even-odd
        // leaves it empty.
        let squares = vec![
            vec![[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]],
            vec![[20.0, 20.0], [40.0, 20.0], [40.0, 40.0], [20.0, 40.0]],
        ];
        let nonzero = mask(
            &Shape::Polygon {
                contours: squares.clone(),
                rule: FillRule::NonZero,
            },
            0.0,
        );
        assert_eq!(area(&nonzero), 700.0);
        assert_eq!(nonzero.get(25, 25), 1.0);
        let even_odd = mask(
            &Shape::Polygon {
                contours: squares,
                rule: FillRule::EvenOdd,
            },
            0.0,
        );
        assert_eq!(area(&even_odd), 600.0);
        assert_eq!(even_odd.get(25, 25), 0.0);
    }

    #[test]
    fn shapes_past_the_edges_are_clipped() {
        let big = Shape::Rect {
            center: [0.0, 0.0],
            size: [40.0, 40.0],
            angle: 0.0,
            radius: 0.0,
        };
        let m = mask(&big, 0.0);
        assert_eq!(area(&m), 400.0);
        let everything = Shape::Rect {
            center: [48.0, 40.0],
            size: [500.0, 500.0],
            angle: 0.3,
            radius: 0.0,
        };
        assert!(
            mask(&everything, 0.0)
                .as_slice()
                .iter()
                .all(|&v| (v - 1.0).abs() < 1e-5)
        );
    }
}
