//! Physical units: where composition pixels land on paper, and conversions between sets.

use dither_base::{Path, PathSet, PenLayer, PointSet};

/// How composition pixels map to millimetres on a page: `mm = offset + pixels · mm_per_unit`,
/// with y down from the page's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub mm_per_unit: f64,
    /// Where the composition's origin lands, in mm from the page's top-left corner.
    pub offset: [f64; 2],
    /// The page size in mm.
    pub page: [f64; 2],
}

impl Placement {
    /// One composition pixel per dot at `dpi`, on a page the size of the composition.
    pub fn dpi(dpi: f64, width: f32, height: f32) -> Self {
        let mm = 25.4 / dpi.max(1e-6);
        Self {
            mm_per_unit: mm,
            offset: [0.0, 0.0],
            page: [f64::from(width) * mm, f64::from(height) * mm],
        }
    }

    /// `mm_per_unit` millimetres per pixel, on a page the size of the composition.
    pub fn scale(mm_per_unit: f64, width: f32, height: f32) -> Self {
        Self {
            mm_per_unit,
            offset: [0.0, 0.0],
            page: [f64::from(width) * mm_per_unit, f64::from(height) * mm_per_unit],
        }
    }

    /// The composition scaled to fit a `page` (mm) inside `margin` on every side, centered.
    pub fn fit(width: f32, height: f32, page: [f64; 2], margin: f64) -> Self {
        let room = [(page[0] - 2.0 * margin).max(1e-6), (page[1] - 2.0 * margin).max(1e-6)];
        let (w, h) = (f64::from(width.max(1e-6)), f64::from(height.max(1e-6)));
        let mm = (room[0] / w).min(room[1] / h);
        Self {
            mm_per_unit: mm,
            offset: [(page[0] - w * mm) * 0.5, (page[1] - h * mm) * 0.5],
            page,
        }
    }

    /// The point in mm.
    pub fn map(&self, p: [f32; 2]) -> [f64; 2] {
        [
            self.offset[0] + f64::from(p[0]) * self.mm_per_unit,
            self.offset[1] + f64::from(p[1]) * self.mm_per_unit,
        ]
    }

    /// A length in mm.
    pub fn length(&self, pixels: f32) -> f64 {
        f64::from(pixels) * self.mm_per_unit
    }

    /// Composition pixels of the smallest feature a device can make (a laser spot, the smallest
    /// printable dot), so generators can keep marks at least that big.
    pub fn pixels(&self, mm: f64) -> f32 {
        (mm / self.mm_per_unit) as f32
    }

    /// The set in millimetres on the page, widths included.
    pub fn apply(&self, set: &PathSet) -> PathSet {
        let mut out = scale_paths(set, self.mm_per_unit as f32);
        let (ox, oy) = (self.offset[0] as f32, self.offset[1] as f32);
        for path in &mut out.paths {
            for p in &mut path.points {
                *p = [p[0] + ox, p[1] + oy];
            }
        }
        out.width = self.page[0] as f32;
        out.height = self.page[1] as f32;
        out
    }
}

/// Coordinates, widths and size multiplied by `factor`.
pub fn scale_paths(set: &PathSet, factor: f32) -> PathSet {
    PathSet {
        width: set.width * factor,
        height: set.height * factor,
        paths: set
            .paths
            .iter()
            .map(|p| Path {
                points: p.points.iter().map(|q| [q[0] * factor, q[1] * factor]).collect(),
                width: p.width * factor,
                ..p.clone()
            })
            .collect(),
        layers: set
            .layers
            .iter()
            .map(|l| PenLayer {
                width: l.width * factor,
                ..l.clone()
            })
            .collect(),
    }
}

/// Positions, radii and size multiplied by `factor`.
pub fn scale_points(set: &PointSet, factor: f32) -> PointSet {
    PointSet {
        width: set.width * factor,
        height: set.height * factor,
        points: set
            .points
            .iter()
            .map(|p| dither_base::Point {
                x: p.x * factor,
                y: p.y * factor,
                radius: p.radius * factor,
                color: p.color,
            })
            .collect(),
    }
}

/// Dots as paths for plotters: each a closed polygon of `segments` sides at its radius, or with
/// fewer than three segments a single point the pen just touches. A point's color is its layer.
pub fn points_to_paths(set: &PointSet, segments: u32, layers: &[PenLayer]) -> PathSet {
    let paths = set
        .points
        .iter()
        .map(|p| {
            if segments < 3 || p.radius <= 0.0 {
                return Path {
                    points: vec![[p.x, p.y]],
                    closed: false,
                    layer: p.color,
                    width: 0.0,
                };
            }
            let points = (0..segments)
                .map(|k| {
                    let a = std::f32::consts::TAU * k as f32 / segments as f32;
                    [p.x + p.radius * libm::cosf(a), p.y + p.radius * libm::sinf(a)]
                })
                .collect();
            Path {
                points,
                closed: true,
                layer: p.color,
                width: 0.0,
            }
        })
        .collect();
    PathSet {
        width: set.width,
        height: set.height,
        paths,
        layers: layers.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_and_fit() {
        let p = Placement::dpi(254.0, 100.0, 50.0);
        assert!((p.mm_per_unit - 0.1).abs() < 1e-12);
        let [x, y] = p.map([10.0, 20.0]);
        assert!((x - 1.0).abs() < 1e-12 && (y - 2.0).abs() < 1e-12);
        assert!((p.page[0] - 10.0).abs() < 1e-9);
        let fit = Placement::fit(200.0, 100.0, [210.0, 297.0], 5.0);
        assert!((fit.mm_per_unit - 1.0).abs() < 1e-12);
        assert!((fit.offset[1] - 98.5).abs() < 1e-9);
        let set = PathSet {
            width: 200.0,
            height: 100.0,
            paths: vec![Path {
                points: vec![[0.0, 0.0], [200.0, 100.0]],
                width: 2.0,
                ..Path::default()
            }],
            layers: Vec::new(),
        };
        let mm = fit.apply(&set);
        assert_eq!(mm.paths[0].points[1], [205.0, 198.5]);
        assert!((mm.paths[0].width - 2.0).abs() < 1e-6);
    }

    #[test]
    fn dots_become_polygons_or_touches() {
        let set = PointSet {
            width: 10.0,
            height: 10.0,
            points: vec![dither_base::Point {
                x: 5.0,
                y: 5.0,
                radius: 2.0,
                color: 1,
            }],
        };
        let rings = points_to_paths(&set, 12, &[]);
        assert_eq!(rings.paths[0].points.len(), 12);
        assert!(rings.paths[0].closed);
        assert_eq!(rings.paths[0].layer, 1);
        assert_eq!(points_to_paths(&set, 0, &[]).paths[0].points, vec![[5.0, 5.0]]);
    }
}
