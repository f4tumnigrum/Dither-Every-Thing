//! Glyph outlines and an exact-area rasterizer for them.
//!
//! The rasterizer accumulates the signed area each edge covers in each pixel and integrates along
//! rows (the method of Raph Levien's font-rs, 2016), so a pixel's value is the fraction of it
//! inside the shape. Curves are flattened finely enough that the error stays far below what 8-bit
//! coverage shows.

use std::fmt::Write;

/// How far a flattened curve may stray from the curve, in pixels.
const TOLERANCE: f32 = 0.02;

/// One step of an outline, in pixels with y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// A glyph's contours. Filled by the non-zero rule.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    pub segments: Vec<Segment>,
}

impl Outline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Adds a closed polygon.
    pub fn polygon(&mut self, points: &[[f32; 2]]) {
        let Some((first, rest)) = points.split_first() else {
            return;
        };
        self.segments.push(Segment::Move(*first));
        self.segments.extend(rest.iter().map(|&p| Segment::Line(p)));
        self.segments.push(Segment::Close);
    }

    /// Adds the rectangle `[x0, x1) × [y0, y1)`, clockwise on screen.
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if x1 > x0 && y1 > y0 {
            self.polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        }
    }

    /// Adds the rectangle wound the other way, which cuts it out of shapes wound clockwise.
    pub fn hole(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if x1 > x0 && y1 > y0 {
            self.polygon(&[[x0, y0], [x0, y1], [x1, y1], [x1, y0]]);
        }
    }

    /// Adds an ellipse as a polygon of `steps` sides, wound `clockwise` or not.
    pub fn ellipse(&mut self, centre: [f32; 2], radii: [f32; 2], steps: u32, clockwise: bool) {
        let points: Vec<[f32; 2]> = (0..steps)
            .map(|i| {
                let mut t = std::f32::consts::TAU * i as f32 / steps as f32;
                if !clockwise {
                    t = -t;
                }
                [
                    centre[0] + radii[0] * libm::cosf(t),
                    centre[1] + radii[1] * libm::sinf(t),
                ]
            })
            .collect();
        self.polygon(&points);
    }

    /// The outline moved by `(dx, dy)` and scaled by `(sx, sy)` about the origin (scale first).
    pub fn transformed(&self, sx: f32, sy: f32, dx: f32, dy: f32) -> Outline {
        let t = |p: [f32; 2]| [p[0] * sx + dx, p[1] * sy + dy];
        Outline {
            segments: self
                .segments
                .iter()
                .map(|s| match *s {
                    Segment::Move(p) => Segment::Move(t(p)),
                    Segment::Line(p) => Segment::Line(t(p)),
                    Segment::Quad(c, p) => Segment::Quad(t(c), t(p)),
                    Segment::Cubic(a, b, p) => Segment::Cubic(t(a), t(b), t(p)),
                    Segment::Close => Segment::Close,
                })
                .collect(),
        }
    }

    /// The outline as closed polygons, curves flattened.
    pub fn polygons(&self) -> Vec<Vec<[f32; 2]>> {
        let mut out = Vec::new();
        let mut current: Vec<[f32; 2]> = Vec::new();
        let mut last = [0.0; 2];
        for s in &self.segments {
            match *s {
                Segment::Move(p) => {
                    if current.len() > 1 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    current.push(p);
                    last = p;
                }
                Segment::Line(p) => {
                    current.push(p);
                    last = p;
                }
                Segment::Quad(c, p) => {
                    let n = steps(distance(last, c) + distance(c, p));
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        current.push([
                            u * u * last[0] + 2.0 * u * t * c[0] + t * t * p[0],
                            u * u * last[1] + 2.0 * u * t * c[1] + t * t * p[1],
                        ]);
                    }
                    last = p;
                }
                Segment::Cubic(a, b, p) => {
                    let n = steps(distance(last, a) + distance(a, b) + distance(b, p));
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        current.push([
                            w0 * last[0] + w1 * a[0] + w2 * b[0] + w3 * p[0],
                            w0 * last[1] + w1 * a[1] + w2 * b[1] + w3 * p[1],
                        ]);
                    }
                    last = p;
                }
                Segment::Close => {
                    if current.len() > 1 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                }
            }
        }
        if current.len() > 1 {
            out.push(current);
        }
        out
    }

    /// The coverage of each pixel of a `width × height` canvas, row by row, from 0 to 1.
    pub fn rasterize(&self, width: u32, height: u32) -> Vec<f32> {
        let mut canvas = Canvas::new(width as usize, height as usize);
        for polygon in self.polygons() {
            for (i, &p) in polygon.iter().enumerate() {
                canvas.line(p, polygon[(i + 1) % polygon.len()]);
            }
        }
        canvas.coverage()
    }

    /// SVG path data, offset by `(dx, dy)`, numbers to two decimals.
    pub fn svg_path(&self, dx: f32, dy: f32, out: &mut String) {
        let n = |v: f32| {
            let r = (v * 100.0).round() / 100.0;
            let hundredths = (v * 100.0).round() as i64;
            if hundredths % 100 == 0 {
                format!("{}", hundredths / 100)
            } else {
                format!("{r}")
            }
        };
        let p = |q: [f32; 2]| format!("{} {}", n(q[0] + dx), n(q[1] + dy));
        for s in &self.segments {
            let _ = match *s {
                Segment::Move(a) => write!(out, "M{}", p(a)),
                Segment::Line(a) => write!(out, "L{}", p(a)),
                Segment::Quad(c, a) => write!(out, "Q{} {}", p(c), p(a)),
                Segment::Cubic(a, b, c) => write!(out, "C{} {} {}", p(a), p(b), p(c)),
                Segment::Close => write!(out, "Z"),
            };
        }
    }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

/// Line segments for a curve whose control polygon is `length` long.
fn steps(length: f32) -> u32 {
    ((length / TOLERANCE).sqrt().ceil() as u32).clamp(1, 256)
}

/// Signed area accumulation. Each row keeps two extra cells so edges at the right border spill
/// into them rather than into the next row.
struct Canvas {
    width: usize,
    height: usize,
    stride: usize,
    acc: Vec<f32>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        let stride = width + 2;
        Self {
            width,
            height,
            stride,
            acc: vec![0.0; stride * height],
        }
    }

    /// Adds the edge from `p0` to `p1`. Parts of the edge left of the canvas move onto its left
    /// border, which leaves the area to their right (all the canvas holds) unchanged; parts right
    /// of it move onto the right border, where they only touch the spill cells.
    fn line(&mut self, p0: [f32; 2], p1: [f32; 2]) {
        let w = self.width as f32;
        let mut cuts = [0.0f32, 1.0, 1.0, 1.0];
        let mut n = 1;
        let dx = p1[0] - p0[0];
        if dx != 0.0 {
            for edge in [0.0, w] {
                let t = (edge - p0[0]) / dx;
                if t > 0.0 && t < 1.0 {
                    cuts[n] = t;
                    n += 1;
                }
            }
        }
        cuts[n] = 1.0;
        cuts[..=n].sort_by(f32::total_cmp);
        let at = |t: f32| [(p0[0] + dx * t).clamp(0.0, w), p0[1] + (p1[1] - p0[1]) * t];
        for i in 0..n {
            self.clipped(at(cuts[i]), at(cuts[i + 1]));
        }
    }

    /// Adds an edge that lies within the canvas's columns.
    fn clipped(&mut self, p0: [f32; 2], p1: [f32; 2]) {
        if (p0[1] - p1[1]).abs() <= f32::EPSILON {
            return;
        }
        let (dir, p0, p1) = if p0[1] < p1[1] { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1[0] - p0[0]) / (p1[1] - p0[1]);
        let mut x = p0[0];
        if p0[1] < 0.0 {
            x -= p0[1] * dxdy;
        }
        let y_start = p0[1].max(0.0) as usize;
        let y_end = (p1[1].ceil().max(0.0) as usize).min(self.height);
        for y in y_start..y_end {
            let row = y * self.stride;
            let dy = ((y + 1) as f32).min(p1[1]) - (y as f32).max(p0[1]);
            let x_next = (x + dxdy * dy).clamp(0.0, self.width as f32);
            let d = dy * dir;
            let (x0, x1) = if x < x_next { (x, x_next) } else { (x_next, x) };
            let x0_floor = x0.floor();
            let x0i = x0_floor as usize;
            let x1_ceil = x1.ceil();
            let x1i = x1_ceil as usize;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + x_next) - x0_floor;
                self.acc[row + x0i] += d - d * xmf;
                self.acc[row + x0i + 1] += d * xmf;
            } else {
                let s = 1.0 / (x1 - x0);
                let x0f = x0 - x0_floor;
                let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
                let x1f = x1 - x1_ceil + 1.0;
                let am = 0.5 * s * x1f * x1f;
                self.acc[row + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.acc[row + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.acc[row + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        self.acc[row + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.acc[row + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.acc[row + x1i] += d * am;
            }
            x = x_next;
        }
    }

    fn coverage(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.width * self.height);
        for row in self.acc.chunks_exact(self.stride) {
            let mut sum = 0.0f32;
            for &a in &row[..self.width] {
                sum += a;
                out.push(sum.abs().min(1.0));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_covers_its_area_exactly() {
        let mut o = Outline::new();
        o.rect(1.5, 0.25, 4.0, 2.0);
        let c = o.rasterize(6, 3);
        let total: f32 = c.iter().sum();
        assert!((total - 2.5 * 1.75).abs() < 1e-4, "{total}");
        assert!((c[1] - 0.5 * 0.75).abs() < 1e-5);
        assert!((c[6 + 2] - 1.0).abs() < 1e-6);
        assert_eq!(c[6 + 4], 0.0);
    }

    #[test]
    fn holes_cut_out_and_curves_keep_their_area() {
        let mut o = Outline::new();
        o.rect(0.0, 0.0, 8.0, 8.0);
        o.hole(2.0, 2.0, 6.0, 6.0);
        let total: f32 = o.rasterize(8, 8).iter().sum();
        assert!((total - 48.0).abs() < 1e-3);

        let mut circle = Outline::new();
        circle.ellipse([8.0, 8.0], [6.0, 6.0], 256, true);
        let area: f32 = circle.rasterize(16, 16).iter().sum();
        assert!((area - std::f32::consts::PI * 36.0).abs() < 0.1, "{area}");
    }

    #[test]
    fn abutting_rectangles_tile_without_seams() {
        let mut o = Outline::new();
        o.rect(0.0, 0.0, 4.0, 4.0);
        o.rect(4.0, 0.0, 8.0, 4.0);
        o.rect(0.0, 4.0, 4.0, 8.0);
        o.rect(0.0, 8.0 / 3.0, 8.0, 16.0 / 3.0);
        let c = o.rasterize(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                // Overlaps count once; the band ends a third of the way into row 5.
                let want = match (x < 4, y) {
                    (true, _) | (false, 0..=4) => 1.0,
                    (false, 5) => 1.0 / 3.0,
                    _ => 0.0,
                };
                assert!((c[y * 8 + x] - want).abs() < 1e-5, "{x},{y}: {}", c[y * 8 + x]);
            }
        }
    }

    #[test]
    fn shapes_off_the_left_edge_still_fill_to_their_right() {
        let mut o = Outline::new();
        o.rect(-3.0, 0.0, 2.0, 1.0);
        let c = o.rasterize(4, 1);
        assert_eq!(c, vec![1.0, 1.0, 0.0, 0.0]);
    }
}
