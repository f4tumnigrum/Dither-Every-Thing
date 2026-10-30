//! Nearest-color search under any [`Metric`], exact, with a grid of candidate lists for large
//! palettes (design §9.2).
//!
//! Up to [`GRID_FROM`] colors, every search compares with every color: eight at a time with SIMD
//! for the Euclidean metrics ([`Nearest`]), one at a time for the others. Above that, a coarse 3D
//! grid over the metric's coordinates keeps, for each cell, the colors that can be the closest to
//! some point in the cell: a color is dropped only when a lower bound of its cost over the whole
//! cell exceeds an upper bound of another color's. The search then compares with the few colors
//! left. Because nothing that could win or tie is dropped and the costs are computed exactly as the
//! plain scan computes them, the result is always the plain scan's, ties included. Queries outside
//! the grid fall back to the plain scan.
//!
//! Cells fill in on first use, and grids are kept per palette and metric, so a palette that is
//! searched again (the next frame of an animation) reuses the cells already built.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::lab::{CIEDE2000_T, ciede2000_g, ciede2000_rc, ciede2000_sl};
use crate::{Metric, Nearest, Palette, Space};

/// Palettes with more colors than this search through a grid.
pub const GRID_FROM: usize = 32;

/// How many grids [`Matcher::new`] keeps for reuse.
const KEEP_GRIDS: usize = 8;

/// Nearest-color search under a [`Metric`]. Ties go to the lower index, as in a plain scan from
/// index 0.
#[derive(Debug, Clone)]
pub struct Matcher {
    metric: Metric,
    coords: Vec<[f32; 3]>,
    /// The SIMD scan for the Euclidean metrics.
    simd: Option<Nearest>,
    grid: Option<Arc<Grid>>,
}

impl Matcher {
    /// A search for `palette` under `metric`, through a grid when the palette has more than
    /// [`GRID_FROM`] colors.
    pub fn new(palette: &Palette, metric: Metric) -> Self {
        let mut matcher = Self::scan(palette, metric);
        if palette.len() > GRID_FROM {
            matcher.grid = Some(Grid::shared(palette, metric, &matcher.coords));
        }
        matcher
    }

    /// A search that always compares with every color.
    pub fn scan(palette: &Palette, metric: Metric) -> Self {
        let coords: Vec<[f32; 3]> = palette.colors().iter().map(|c| metric.coords(c.linear())).collect();
        // The space only labels the search; the coordinates are the metric's own.
        let space = if metric == Metric::Rgb {
            Space::Srgb
        } else {
            Space::Oklab
        };
        let simd = metric
            .is_euclidean()
            .then(|| Nearest::from_coords(space, coords.clone()));
        Self {
            metric,
            coords,
            simd,
            grid: None,
        }
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// The palette colors in [`Metric::coords`].
    pub fn coords(&self) -> &[[f32; 3]] {
        &self.coords
    }

    /// Whether searches go through a grid.
    pub fn uses_grid(&self) -> bool {
        self.grid.is_some()
    }

    /// The index of the closest color to `c`, given in [`Metric::coords`]. Always the same as
    /// [`Matcher::find_plain`].
    #[inline]
    pub fn find(&self, c: [f32; 3]) -> usize {
        if let Some(grid) = &self.grid
            && let Some(cell) = grid.cell_of(c)
        {
            // Candidates come by their lower bound, so once one's bound passes the best cost so far
            // none after it can win; among equal costs the lowest index wins, as in the scan.
            let mut best = (usize::MAX, f64::INFINITY);
            for &(bound, i) in grid.candidates(cell) {
                if bound > best.1 {
                    break;
                }
                let i = usize::from(i);
                let cost = self.metric.cost(c, self.coords[i]);
                if cost.total_cmp(&best.1).then(i.cmp(&best.0)).is_lt() {
                    best = (i, cost);
                }
            }
            return best.0;
        }
        match &self.simd {
            Some(nearest) => nearest.find(c),
            None => self.find_plain(c),
        }
    }

    /// The index of the closest color to a linear-light color.
    pub fn find_linear(&self, rgb: [f32; 3]) -> usize {
        self.find(self.metric.coords(rgb))
    }

    /// The reference search: [`Metric::cost`] to every color in order, keeping the first smallest.
    pub fn find_plain(&self, c: [f32; 3]) -> usize {
        let mut best = (0, f64::INFINITY);
        for (i, &p) in self.coords.iter().enumerate() {
            let cost = self.metric.cost(c, p);
            if cost < best.1 {
                best = (i, cost);
            }
        }
        best.0
    }
}

/// The colors that may be closest in one cell, `(lower bound of the cost, index)` by bound.
type Candidates = Box<[(f64, u8)]>;

/// Candidate lists over a box of a metric's coordinates.
#[derive(Debug)]
struct Grid {
    palette: Palette,
    metric: Metric,
    coords: Vec<[f32; 3]>,
    low: [f32; 3],
    /// Cells per unit along each axis.
    density: [f32; 3],
    /// Cell size along each axis, in coordinates.
    step: [f64; 3],
    side: usize,
    cells: Vec<OnceLock<Candidates>>,
}

static GRIDS: Mutex<Vec<Arc<Grid>>> = Mutex::new(Vec::new());

impl Grid {
    /// The grid for `palette` and `metric`, from the ones kept or new.
    fn shared(palette: &Palette, metric: Metric, coords: &[[f32; 3]]) -> Arc<Self> {
        let mut grids = GRIDS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = grids.iter().position(|g| g.metric == metric && g.palette == *palette) {
            let grid = grids.remove(at);
            grids.insert(0, grid.clone());
            return grid;
        }
        let grid = Arc::new(Self::new(palette, metric, coords));
        grids.insert(0, grid.clone());
        grids.truncate(KEEP_GRIDS);
        grid
    }

    fn new(palette: &Palette, metric: Metric, coords: &[[f32; 3]]) -> Self {
        // The box holds the palette and the sRGB gamut, found on a lattice over the cube's faces and
        // widened a little, since extremes can fall between lattice points.
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        let mut include = |c: [f32; 3]| {
            for k in 0..3 {
                low[k] = low[k].min(c[k]);
                high[k] = high[k].max(c[k]);
            }
        };
        coords.iter().copied().for_each(&mut include);
        const STEPS: u16 = 16;
        for face in 0..6 {
            for i in 0..=STEPS {
                for j in 0..=STEPS {
                    let (u, v) = (f32::from(i) / f32::from(STEPS), f32::from(j) / f32::from(STEPS));
                    let fixed = if face < 3 { 0.0 } else { 1.0 };
                    let rgb = match face % 3 {
                        0 => [fixed, u, v],
                        1 => [u, fixed, v],
                        _ => [u, v, fixed],
                    };
                    include(metric.coords(rgb));
                }
            }
        }
        // About four cells across the typical gap between colors.
        // CIEDE2000's bounds are looser, so its cells are finer, up to 48³.
        let (per_gap, most) = if metric == Metric::Ciede2000 {
            (8.0, 48.0)
        } else {
            (4.0, 32.0)
        };
        let side = (libm::cbrt(palette.len() as f64) * per_gap).round().clamp(8.0, most) as usize;
        let mut density = [0.0; 3];
        let mut step = [0.0; 3];
        for k in 0..3 {
            let margin = (high[k] - low[k]).max(1e-6) * 0.02;
            low[k] -= margin;
            high[k] += margin;
            density[k] = side as f32 / (high[k] - low[k]);
            step[k] = f64::from(high[k] - low[k]) / side as f64;
        }
        Self {
            palette: palette.clone(),
            metric,
            coords: coords.to_vec(),
            low,
            density,
            step,
            side,
            cells: (0..side * side * side).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The cell holding `c`, unless it lies outside the grid (or is not a number).
    #[inline]
    fn cell_of(&self, c: [f32; 3]) -> Option<usize> {
        let mut index = 0;
        for ((v, low), density) in c.into_iter().zip(self.low).zip(self.density) {
            let t = (v - low) * density;
            if !(t >= 0.0 && t < self.side as f32) {
                return None;
            }
            index = index * self.side + (t as usize).min(self.side - 1);
        }
        Some(index)
    }

    fn candidates(&self, cell: usize) -> &[(f64, u8)] {
        self.cells[cell].get_or_init(|| self.build(cell))
    }

    /// The colors that can be closest somewhere in `cell`, with lower bounds of their costs there
    /// (less a margin for rounding), by bound.
    fn build(&self, cell: usize) -> Candidates {
        let at = [
            cell / (self.side * self.side),
            cell / self.side % self.side,
            cell % self.side,
        ];
        // Widened by a thousandth of a cell, more than rounding can misplace a query by.
        let cell_box: [[f64; 2]; 3] = std::array::from_fn(|k| {
            let low = f64::from(self.low[k]) + at[k] as f64 * self.step[k];
            let margin = self.step[k] * 1e-3;
            [low - margin, low + self.step[k] + margin]
        });
        let bounds: Vec<[f64; 2]> = self
            .coords
            .iter()
            .map(|&p| cost_bounds(self.metric, &cell_box, p))
            .collect();
        let best_upper = bounds.iter().map(|b| b[1]).fold(f64::INFINITY, f64::min);
        // Relative margins far above the rounding of a computed cost.
        let limit = best_upper * (1.0 + 1e-4) + 1e-12;
        let mut kept: Vec<(f64, u8)> = bounds
            .iter()
            .enumerate()
            .filter(|(_, b)| b[0] <= limit)
            .map(|(i, b)| (b[0] * (1.0 - 1e-4) - 1e-12, i as u8))
            .collect();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        kept.into_boxed_slice()
    }
}

/// The distance from `v` to the interval, and the farthest distance from `v` to a point in it.
fn reach(v: f64, [low, high]: [f64; 2]) -> [f64; 2] {
    let near = if v < low {
        low - v
    } else if v > high {
        v - high
    } else {
        0.0
    };
    [near, (v - low).abs().max((high - v).abs())]
}

/// Lower and upper bounds of [`Metric::cost`] from any point of `cell` to `p`.
fn cost_bounds(metric: Metric, cell: &[[f64; 2]; 3], p: [f32; 3]) -> [f64; 2] {
    let p = p.map(f64::from);
    let [r0, r1, r2] = [0, 1, 2].map(|k| reach(p[k], cell[k]));
    match metric {
        Metric::Rgb | Metric::Oklab | Metric::LuminanceWeighted => [
            r0[0] * r0[0] + r1[0] * r1[0] + r2[0] * r2[0],
            r0[1] * r0[1] + r1[1] * r1[1] + r2[1] * r2[1],
        ],
        Metric::Redmean => {
            // The weights depend on the mean red, which ranges over half the cell's red span.
            let k = 255.0 / 256.0;
            let mean_red = [(cell[0][0] + p[0]) / 2.0, (cell[0][1] + p[0]) / 2.0];
            let red = [2.0 + mean_red[0] * k, 2.0 + mean_red[1] * k];
            let blue = [2.0 + (1.0 - mean_red[1]) * k, 2.0 + (1.0 - mean_red[0]) * k];
            [
                red[0] * r0[0] * r0[0] + 4.0 * r1[0] * r1[0] + blue[0] * r2[0] * r2[0],
                red[1] * r0[1] * r0[1] + 4.0 * r1[1] * r1[1] + blue[1] * r2[1] * r2[1],
            ]
        }
        Metric::Ciede2000 => ciede2000_bounds(cell, p, [r0, r1, r2]),
    }
}

/// An arc of hue angles, in degrees: where it starts and how far it runs counterclockwise.
#[derive(Debug, Clone, Copy)]
struct HueArc {
    start: f64,
    span: f64,
}

fn circular(x: f64, y: f64) -> f64 {
    let d = (x - y).rem_euclid(360.0);
    d.min(360.0 - d)
}

impl HueArc {
    /// The hues of the points of a box in the `a`–`b` plane, or `None` if it holds the origin.
    fn of_box(a: [f64; 2], b: [f64; 2]) -> Option<Self> {
        if a[0] <= 0.0 && a[1] >= 0.0 && b[0] <= 0.0 && b[1] >= 0.0 {
            return None;
        }
        let centre = libm::atan2((b[0] + b[1]) / 2.0, (a[0] + a[1]) / 2.0).to_degrees();
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for (x, y) in [(a[0], b[0]), (a[0], b[1]), (a[1], b[0]), (a[1], b[1])] {
            let relative = (libm::atan2(y, x).to_degrees() - centre + 180.0).rem_euclid(360.0) - 180.0;
            low = low.min(relative);
            high = high.max(relative);
        }
        Some(Self {
            start: (centre + low).rem_euclid(360.0),
            span: high - low,
        })
    }

    fn contains(self, h: f64) -> bool {
        (h - self.start).rem_euclid(360.0) <= self.span
    }

    fn end(self) -> f64 {
        self.start + self.span
    }

    fn meets(self, other: Self) -> bool {
        self.contains(other.start) || other.contains(self.start)
    }

    /// The least hue difference between points of the two arcs.
    fn gap(self, other: Self) -> f64 {
        if self.meets(other) {
            return 0.0;
        }
        [self.start, self.end()]
            .into_iter()
            .flat_map(|x| [other.start, other.end()].map(|y| circular(x, y)))
            .fold(f64::INFINITY, f64::min)
    }

    /// The greatest hue difference between points of the two arcs.
    fn reach(self, other: Self) -> f64 {
        let opposite = Self {
            start: (self.start + 180.0).rem_euclid(360.0),
            span: self.span,
        };
        if opposite.meets(other) {
            return 180.0;
        }
        [self.start, self.end()]
            .into_iter()
            .flat_map(|x| [other.start, other.end()].map(|y| circular(x, y)))
            .fold(0.0, f64::max)
    }

    /// The smallest arc holding both, if it is shorter than a half turn: then the shorter way
    /// between any hue of one and any of the other, and so the CIEDE2000 mean hue, lies in it.
    fn hull(self, other: Self) -> Option<Self> {
        let from_self = self.span.max((other.start - self.start).rem_euclid(360.0) + other.span);
        let from_other = other.span.max((self.start - other.start).rem_euclid(360.0) + self.span);
        let hull = if from_self <= from_other {
            Self {
                start: self.start,
                span: from_self,
            }
        } else {
            Self {
                start: other.start,
                span: from_other,
            }
        };
        (hull.span < 180.0).then_some(hull)
    }

    /// The least `|h − 275|` over the hues of the arc, as the formula measures them in `0..360`.
    fn distance_to_275(self) -> f64 {
        if self.contains(275.0) {
            return 0.0;
        }
        let interval = |low: f64, high: f64| {
            if 275.0 < low {
                low - 275.0
            } else if 275.0 > high {
                275.0 - high
            } else {
                0.0
            }
        };
        if self.end() <= 360.0 {
            interval(self.start, self.end())
        } else {
            interval(self.start, 360.0).min(interval(0.0, self.end() - 360.0))
        }
    }
}

/// The interval of `x` over a range of a nonnegative value, `[low, high]`, as `(nearest, farthest)`
/// differences from the interval `[c0, c1]`.
fn interval_gap([x0, x1]: [f64; 2], [c0, c1]: [f64; 2]) -> [f64; 2] {
    let near = if x1 < c0 {
        c0 - x1
    } else if x0 > c1 {
        x0 - c1
    } else {
        0.0
    };
    [near, (x1 - c0).abs().max((c1 - x0).abs())]
}

/// Bounds of ΔE₀₀ between any point of a CIELAB box and `p`.
///
/// With `x = ΔC'/S_C` and `y = ΔH'/S_H`, ΔE₀₀² = (ΔL/S_L)² + x² + y² + R_T·x·y, and since
/// |x·y| ≤ (x² + y²)/2 the last three terms lie within (1 ± |R_T|/2)(x² + y²). Each quantity is
/// bounded from the box: chroma and hue ranges (with `a` stretched by the pair's `1 + G`, which is
/// shared by both colors), the weights `S_L`, `S_C`, `S_H` and `R_C` from the ranges of mean
/// lightness and chroma, `R_T`'s rotation from how close the mean hue can come to 275°, and the
/// hue weighting `T` by its range over all hues. ΔH'² = 4·C'₁·C'₂·sin²(Δh'/2), and
/// ΔC'² + ΔH'² = Δa'² + Δb'².
fn ciede2000_bounds(cell: &[[f64; 2]; 3], p: [f64; 3], reach: [[f64; 2]; 3]) -> [f64; 2] {
    let [l_reach, a_reach, b_reach] = reach;
    let (a, b) = (cell[1], cell[2]);
    let near_a = reach_signed(0.0, a);
    let near_b = reach_signed(0.0, b);
    let far_a = a[0].abs().max(a[1].abs());
    let far_b = b[0].abs().max(b[1].abs());
    let chroma_p = libm::hypot(p[1], p[2]);
    let chroma_q = [libm::hypot(near_a, near_b), libm::hypot(far_a, far_b)];
    let mean_c = [(chroma_q[0] + chroma_p) / 2.0, (chroma_q[1] + chroma_p) / 2.0];
    // G falls as chroma rises, so the stretch 1 + G ranges between its values at the ends.
    let stretch = [1.0 + ciede2000_g(mean_c[1]), 1.0 + ciede2000_g(mean_c[0])];
    let cq = [
        libm::hypot(stretch[0] * near_a, near_b),
        libm::hypot(stretch[1] * far_a, far_b),
    ];
    let cp = [
        libm::hypot(stretch[0] * p[1], p[2]),
        libm::hypot(stretch[1] * p[1], p[2]),
    ];
    let mean_cp = [(cq[0] + cp[0]) / 2.0, (cq[1] + cp[1]) / 2.0];
    let sc = [1.0 + 0.045 * mean_cp[0], 1.0 + 0.045 * mean_cp[1]];
    let sh = [
        1.0 + 0.015 * mean_cp[0] * CIEDE2000_T[0],
        1.0 + 0.015 * mean_cp[1] * CIEDE2000_T[1],
    ];
    let delta_c = interval_gap(cq, cp);
    // Hue arcs of the stretched box and of p's stretched point.
    let stretched = |lo: f64, hi: f64| {
        let ends = [stretch[0] * lo, stretch[1] * lo, stretch[0] * hi, stretch[1] * hi];
        [
            ends.iter().copied().fold(f64::INFINITY, f64::min),
            ends.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ]
    };
    let arc_q = HueArc::of_box(stretched(a[0], a[1]), b);
    let arc_p = HueArc::of_box(stretched(p[1], p[1]), [p[2], p[2]]);
    let (mut dh_low, mut dh_high) = (0.0, 4.0 * cq[1] * cp[1]);
    let mut rotation = 60f64;
    if let (Some(q), Some(pp)) = (arc_q, arc_p) {
        let half_sin = |degrees: f64| libm::sin((degrees / 2.0).to_radians());
        dh_low = 4.0 * cq[0] * cp[0] * half_sin(q.gap(pp)).powi(2);
        dh_high = 4.0 * cq[1] * cp[1] * half_sin(q.reach(pp)).powi(2);
        if let Some(hull) = q.hull(pp) {
            let d = hull.distance_to_275() / 25.0;
            rotation = 2.0 * 30.0 * libm::exp(-d * d);
        }
    }
    // ΔC'² + ΔH'² is at most the stretched distance.
    let span_high = stretch[1] * stretch[1] * a_reach[1] * a_reach[1] + b_reach[1] * b_reach[1];
    let dh_high = dh_high.min(span_high);
    let rt = libm::sin(rotation.to_radians()) * ciede2000_rc(mean_cp[1]);
    // S_L grows with the distance of the mean lightness from 50.
    let mean_l = [(cell[0][0] + p[0]) / 2.0, (cell[0][1] + p[0]) / 2.0];
    let nearest_50 = 50f64.clamp(mean_l[0], mean_l[1]);
    let farthest_50 = if (mean_l[0] - 50.0).abs() > (mean_l[1] - 50.0).abs() {
        mean_l[0]
    } else {
        mean_l[1]
    };
    let sl = [ciede2000_sl(nearest_50), ciede2000_sl(farthest_50)];
    let x2 = [(delta_c[0] / sc[1]).powi(2), (delta_c[1] / sc[0]).powi(2)];
    let y2 = [dh_low / (sh[1] * sh[1]), dh_high / (sh[0] * sh[0])];
    let lower = (l_reach[0] / sl[1]).powi(2) + (1.0 - rt / 2.0).max(0.0) * (x2[0] + y2[0]);
    let upper = (l_reach[1] / sl[0]).powi(2) + (1.0 + rt / 2.0) * (x2[1] + y2[1]);
    [libm::sqrt(lower), libm::sqrt(upper)]
}

/// The point of the interval closest to `v`.
fn reach_signed(v: f64, [low, high]: [f64; 2]) -> f64 {
    v.clamp(low, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb8;
    use crate::lab::ciede2000;

    fn queries() -> impl Iterator<Item = [f32; 3]> {
        // A lattice over the cube and a little beyond it, plus hashed points.
        let lattice = (0..9u32 * 9 * 9).map(|i| [i % 9, i / 9 % 9, i / 81].map(|v| v as f32 / 8.0 * 1.1 - 0.05));
        let hashed = (0..2000u64).map(|i| {
            let h = dither_base::hash::mix64(i + 1);
            [h, h >> 21, h >> 42].map(|v| (v & 0x1f_ffff) as f32 / 0x1f_ffff as f32)
        });
        lattice.chain(hashed)
    }

    #[test]
    fn grids_agree_with_a_plain_scan() {
        for name in ["websafe", "vga", "nes", "ega", "riso"] {
            let palette = Palette::named(name).unwrap();
            for metric in Metric::ALL {
                let matcher = Matcher::new(&palette, metric);
                assert!(matcher.uses_grid());
                for rgb in queries() {
                    let c = metric.coords(rgb);
                    assert_eq!(matcher.find(c), matcher.find_plain(c), "{name} {metric:?} {rgb:?}");
                }
            }
        }
    }

    #[test]
    fn small_palettes_scan_and_agree() {
        let palette = Palette::named("pico-8").unwrap();
        for metric in Metric::ALL {
            let matcher = Matcher::new(&palette, metric);
            assert!(!matcher.uses_grid());
            for (i, c) in palette.colors().iter().enumerate() {
                assert_eq!(matcher.find_linear(c.linear()), i, "{metric:?} {c}");
            }
            for rgb in queries().take(500) {
                let c = metric.coords(rgb);
                assert_eq!(matcher.find(c), matcher.find_plain(c));
            }
        }
    }

    #[test]
    fn ties_go_to_the_lower_index() {
        let mut colors = vec![Rgb8::new(10, 20, 30); 40];
        colors.push(Rgb8::WHITE);
        let palette = Palette::new(colors).unwrap();
        for metric in Metric::ALL {
            let matcher = Matcher::new(&palette, metric);
            assert_eq!(matcher.find_linear([0.0; 3]), 0, "{metric:?}");
            assert_eq!(matcher.find_linear([1.0; 3]), 40, "{metric:?}");
        }
    }

    #[test]
    fn ciede2000_bounds_hold() {
        // Boxes of many sizes all over Lab, some around the gray axis and the blues where the
        // rotation term is strongest, against colors everywhere, sampled densely inside.
        let unit =
            |seed: u64, i: u32, k: u32| f64::from(dither_base::hash::to_unit(dither_base::hash::coord(seed, i, k, 0)));
        let palette = Palette::named("vga").unwrap();
        let mut targets: Vec<[f64; 3]> = palette
            .colors()
            .iter()
            .step_by(3)
            .map(|c| crate::linear_to_lab(c.linear()).map(f64::from))
            .collect();
        targets.extend((0..40).map(|i| {
            [
                unit(5, i, 0) * 100.0,
                unit(5, i, 1) * 200.0 - 100.0,
                unit(5, i, 2) * 200.0 - 100.0,
            ]
        }));
        targets.push([30.0, 60.0, -100.0]);
        targets.push([50.0, 0.0, 0.0]);
        for n in 0..160u32 {
            let size = [0.5, 2.0, 6.0, 15.0][(n % 4) as usize];
            let centre = match n % 5 {
                0 => [
                    unit(3, n, 0) * 100.0,
                    unit(3, n, 1) * 8.0 - 4.0,
                    unit(3, n, 2) * 8.0 - 4.0,
                ],
                1 => [
                    unit(3, n, 0) * 60.0 + 10.0,
                    20.0 + unit(3, n, 1) * 50.0,
                    -40.0 - unit(3, n, 2) * 70.0,
                ],
                _ => [
                    unit(3, n, 0) * 100.0,
                    unit(3, n, 1) * 200.0 - 100.0,
                    unit(3, n, 2) * 200.0 - 100.0,
                ],
            };
            let cell: [[f64; 2]; 3] = std::array::from_fn(|k| [centre[k] - size / 2.0, centre[k] + size / 2.0]);
            for &p in &targets {
                let [low, high] = cost_bounds(Metric::Ciede2000, &cell, p.map(|v| v as f32));
                let p = p.map(|v| f64::from(v as f32));
                for i in 0..216u32 {
                    let t = [i % 6, i / 6 % 6, i / 36].map(|v| f64::from(v) / 5.0);
                    let x: [f64; 3] = std::array::from_fn(|k| cell[k][0] + (cell[k][1] - cell[k][0]) * t[k]);
                    let d = ciede2000(x, p);
                    assert!(
                        low <= d + 1e-9 && d <= high + 1e-9,
                        "{cell:?} {p:?} {x:?}: {low} <= {d} <= {high}"
                    );
                }
            }
        }
    }
}
