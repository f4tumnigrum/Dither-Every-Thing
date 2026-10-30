//! Previews: points and paths drawn into a linear-light image with anti-aliased edges.
//!
//! Coverage comes from the distance to the shape: `clamp(r − d + 0.5, 0, 1)` at each pixel center,
//! about a one-pixel ramp. Marks thinner than a pixel keep their ink by fading instead of
//! shrinking. Each path's coverage is the maximum over its segments, so joints do not darken.

use dither_base::{Image, Layout, PathSet, Plane, PointSet, Transfer};
use dither_color::Rgb8;

use crate::geom::P2;

#[derive(Debug, Clone, PartialEq)]
pub struct RasterOptions {
    /// Output pixels per unit of the set.
    pub scale: f32,
    /// Paper, linear light.
    pub background: [f32; 3],
    /// Inks by point color or path layer, linear light, when the set's layers do not say.
    pub colors: Vec<[f32; 3]>,
    /// Stroke width for paths and layers without one, in units of the set.
    pub width: f32,
    /// Multiplies every dot radius.
    pub radius_scale: f32,
}

impl Default for RasterOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            background: [1.0; 3],
            colors: vec![[0.0; 3]],
            width: 1.0,
            radius_scale: 1.0,
        }
    }
}

struct Canvas {
    width: u32,
    height: u32,
    planes: [Vec<f32>; 3],
}

impl Canvas {
    fn new(width: f32, height: f32, options: &RasterOptions) -> Self {
        let w = (width * options.scale).ceil().max(1.0) as u32;
        let h = (height * options.scale).ceil().max(1.0) as u32;
        let len = w as usize * h as usize;
        Self {
            width: w,
            height: h,
            planes: options.background.map(|c| vec![c; len]),
        }
    }

    fn blend(&mut self, i: usize, ink: [f32; 3], a: f32) {
        for (plane, ink) in self.planes.iter_mut().zip(ink) {
            let v = &mut plane[i];
            *v += (ink - *v) * a;
        }
    }

    fn image(self) -> Image {
        let (w, h) = (self.width, self.height);
        let planes = self
            .planes
            .map(|p| Plane::from_vec(w, h, p).expect("sized to the canvas"))
            .to_vec();
        Image::new(Layout::Rgb, Transfer::Linear, planes).expect("three planes of one size")
    }

    /// The pixel range covering `lo..hi` in output pixels, clipped to the canvas.
    fn span(&self, lo: P2, hi: P2) -> Option<(u32, u32, u32, u32)> {
        let x0 = lo[0].floor().max(0.0) as u32;
        let y0 = lo[1].floor().max(0.0) as u32;
        let x1 = (hi[0].ceil().max(0.0) as u32).min(self.width);
        let y1 = (hi[1].ceil().max(0.0) as u32).min(self.height);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }
}

/// A radius that draws at least a pixel-sized ramp, and the opacity that keeps the ink of a
/// smaller mark.
fn visible(radius: f32) -> (f32, f32) {
    const MIN: f32 = 0.6;
    if radius >= MIN {
        (radius, 1.0)
    } else {
        (MIN, (radius / MIN) * (radius / MIN))
    }
}

fn ink(options: &RasterOptions, index: u16) -> [f32; 3] {
    let colors = &options.colors;
    if colors.is_empty() {
        [0.0; 3]
    } else {
        colors[usize::from(index) % colors.len()]
    }
}

/// Dots as anti-aliased discs.
pub fn rasterize_points(set: &PointSet, options: &RasterOptions) -> Image {
    let mut canvas = Canvas::new(set.width, set.height, options);
    let s = options.scale;
    for p in &set.points {
        let (cx, cy) = (p.x * s, p.y * s);
        let (r, alpha) = visible(p.radius * options.radius_scale * s);
        let Some((x0, y0, x1, y1)) = canvas.span([cx - r - 1.0, cy - r - 1.0], [cx + r + 1.0, cy + r + 1.0]) else {
            continue;
        };
        let color = ink(options, p.color);
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let cov = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * alpha;
                if cov > 0.0 {
                    canvas.blend(y as usize * canvas.width as usize + x as usize, color, cov);
                }
            }
        }
    }
    canvas.image()
}

/// Paths as anti-aliased strokes with round caps and joins, each in its layer's color and width
/// (or the path's own width).
pub fn rasterize_paths(set: &PathSet, options: &RasterOptions) -> Image {
    let mut canvas = Canvas::new(set.width, set.height, options);
    let s = options.scale;
    let mut coverage: Vec<f32> = Vec::new();
    for path in &set.paths {
        if path.points.is_empty() {
            continue;
        }
        let layer = set.layers.get(usize::from(path.layer));
        let color = layer.map_or_else(|| ink(options, path.layer), |l| Rgb8::from_u32(l.color).linear());
        let width = if path.width > 0.0 {
            path.width
        } else {
            layer.map_or(options.width, |l| if l.width > 0.0 { l.width } else { options.width })
        };
        let (half, alpha) = visible(width * s * 0.5);
        let points: Vec<P2> = path.points.iter().map(|p| [p[0] * s, p[1] * s]).collect();
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &points {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        let grow = half + 1.0;
        let Some((bx0, by0, bx1, by1)) = canvas.span([lo[0] - grow, lo[1] - grow], [hi[0] + grow, hi[1] + grow]) else {
            continue;
        };
        let bw = (bx1 - bx0) as usize;
        coverage.clear();
        coverage.resize(bw * (by1 - by0) as usize, 0.0);
        let mut segments: Vec<(P2, P2)> = points.windows(2).map(|w| (w[0], w[1])).collect();
        if path.closed && points.len() > 2 {
            segments.push((points[points.len() - 1], points[0]));
        }
        if segments.is_empty() {
            segments.push((points[0], points[0]));
        }
        for (a, b) in segments {
            let lo = [a[0].min(b[0]) - grow, a[1].min(b[1]) - grow];
            let hi = [a[0].max(b[0]) + grow, a[1].max(b[1]) + grow];
            let Some((x0, y0, x1, y1)) = canvas.span(lo, hi) else {
                continue;
            };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            for y in y0.max(by0)..y1.min(by1) {
                let py = y as f32 + 0.5 - a[1];
                for x in x0.max(bx0)..x1.min(bx1) {
                    let px = x as f32 + 0.5 - a[0];
                    let t = if len2 > 0.0 {
                        ((px * dx + py * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let (ex, ey) = (px - t * dx, py - t * dy);
                    let cov = (half - (ex * ex + ey * ey).sqrt() + 0.5).clamp(0.0, 1.0);
                    let slot = &mut coverage[(y - by0) as usize * bw + (x - bx0) as usize];
                    *slot = slot.max(cov);
                }
            }
        }
        for y in by0..by1 {
            for x in bx0..bx1 {
                let cov = coverage[(y - by0) as usize * bw + (x - bx0) as usize] * alpha;
                if cov > 0.0 {
                    canvas.blend(y as usize * canvas.width as usize + x as usize, color, cov);
                }
            }
        }
    }
    canvas.image()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Path, Point};

    fn mean(image: &Image) -> f32 {
        let p = &image.planes()[0];
        p.as_slice().iter().sum::<f32>() / p.len() as f32
    }

    #[test]
    fn a_disc_covers_its_area() {
        let set = PointSet {
            width: 40.0,
            height: 40.0,
            points: vec![Point {
                x: 20.0,
                y: 20.0,
                radius: 8.0,
                color: 0,
            }],
        };
        let image = rasterize_points(&set, &RasterOptions::default());
        let ink = 1600.0 * (1.0 - mean(&image));
        let want = std::f32::consts::PI * 64.0;
        assert!((ink - want).abs() / want < 0.02, "{ink} vs {want}");
        // Twice the scale, twice the size.
        let big = rasterize_points(
            &set,
            &RasterOptions {
                scale: 2.0,
                ..RasterOptions::default()
            },
        );
        assert_eq!((big.width(), big.height()), (80, 80));
    }

    #[test]
    fn a_stroke_covers_length_times_width() {
        let set = PathSet {
            width: 100.0,
            height: 20.0,
            paths: vec![Path {
                points: vec![[10.0, 10.0], [50.0, 10.0], [90.0, 10.0]],
                width: 3.0,
                ..Path::default()
            }],
            layers: Vec::new(),
        };
        let image = rasterize_paths(&set, &RasterOptions::default());
        let ink = 2000.0 * (1.0 - mean(&image));
        // A capsule: 80 × 3 plus two half discs.
        let want = 80.0 * 3.0 + std::f32::consts::PI * 2.25;
        assert!((ink - want).abs() / want < 0.03, "{ink} vs {want}");
    }
}
