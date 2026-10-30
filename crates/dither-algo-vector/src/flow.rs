//! Evenly spaced streamlines along a flow field (Jobard and Lefer 1997, "Creating Evenly-Spaced
//! Streamlines of Arbitrary Density").
//!
//! A streamline grows forward and backward from a seed with midpoint (RK2) steps, stopping when it
//! comes within `test · separation` of another line, leaves the picture, reaches paper or a weak
//! field, or turns back on itself. New seeds are tried at `separation` on both sides of every
//! point of every finished line, oldest line first, so the lines fill the picture front by front.
//! The separation follows the tone, so dark areas get denser lines.
//!
//! The field is a line field: directions `v` and `−v` mean the same, as edge tangent flow and
//! structure tensors produce. Each step keeps the sign that continues the previous one.

use std::collections::VecDeque;

use dither_base::{CancelToken, Image, Layout, Path, PathSet, Plane};

use crate::Error;
use crate::geom::{P2, bilinear};
use crate::grid::Dynamic;

/// A flow field: a unit direction and a strength per pixel.
#[derive(Debug, Clone)]
pub struct FlowField {
    pub dx: Plane<f32>,
    pub dy: Plane<f32>,
    /// `0..=1`: coherence or edge strength. Lines stop where it falls below a threshold.
    pub strength: Plane<f32>,
}

impl FlowField {
    /// From a flow-field image (`Layout::Rgb` or `Rgba`): R and G are the direction, B the
    /// strength. Other layouts are not flow fields.
    pub fn from_image(image: &Image) -> Result<Self, Error> {
        if !matches!(image.layout(), Layout::Rgb | Layout::Rgba) {
            return Err(Error::Invalid(
                "a flow field is an RGB image: direction in R and G, strength in B".into(),
            ));
        }
        let p = image.planes();
        Ok(Self {
            dx: p[0].clone(),
            dy: p[1].clone(),
            strength: p[2].clone(),
        })
    }

    /// The field as an RGB image, as flow fields travel between nodes.
    pub fn to_planes(&self) -> [Plane<f32>; 3] {
        [self.dx.clone(), self.dy.clone(), self.strength.clone()]
    }

    /// One direction everywhere, at full strength.
    pub fn uniform(width: u32, height: u32, angle_deg: f32) -> Self {
        let a = angle_deg.to_radians();
        Self {
            dx: Plane::new(width, height, libm::cosf(a)),
            dy: Plane::new(width, height, libm::sinf(a)),
            strength: Plane::new(width, height, 1.0),
        }
    }

    /// The isophote directions of `tones`, along which the tone stays the same: the minor
    /// eigenvector of the structure tensor (Bigün and Granlund 1987) smoothed over `radius`
    /// pixels, with coherence `((λ1 − λ2) / (λ1 + λ2))²` as the strength. Used when no flow field
    /// is given.
    pub fn isophotes(tones: &Plane<f32>, radius: u32) -> Self {
        let (w, h) = (tones.width(), tones.height());
        let at = |x: i64, y: i64| tones.get(x.clamp(0, i64::from(w) - 1) as u32, y.clamp(0, i64::from(h) - 1) as u32);
        let mut jxx = Plane::new(w, h, 0.0f32);
        let mut jxy = Plane::new(w, h, 0.0f32);
        let mut jyy = Plane::new(w, h, 0.0f32);
        for y in 0..h {
            for x in 0..w {
                let (xi, yi) = (i64::from(x), i64::from(y));
                // Sobel, which smooths across the derivative.
                let gx = (at(xi + 1, yi - 1) + 2.0 * at(xi + 1, yi) + at(xi + 1, yi + 1))
                    - (at(xi - 1, yi - 1) + 2.0 * at(xi - 1, yi) + at(xi - 1, yi + 1));
                let gy = (at(xi - 1, yi + 1) + 2.0 * at(xi, yi + 1) + at(xi + 1, yi + 1))
                    - (at(xi - 1, yi - 1) + 2.0 * at(xi, yi - 1) + at(xi + 1, yi - 1));
                jxx.set(x, y, gx * gx);
                jxy.set(x, y, gx * gy);
                jyy.set(x, y, gy * gy);
            }
        }
        let (jxx, jxy, jyy) = (box_blur(&jxx, radius), box_blur(&jxy, radius), box_blur(&jyy, radius));
        let mut dx = Plane::new(w, h, 1.0f32);
        let mut dy = Plane::new(w, h, 0.0f32);
        let mut strength = Plane::new(w, h, 0.0f32);
        for y in 0..h {
            for x in 0..w {
                let (a, b, c) = (jxx.get(x, y), jxy.get(x, y), jyy.get(x, y));
                let trace = a + c;
                // The gradient direction; the tangent is perpendicular.
                let theta = 0.5 * libm::atan2f(2.0 * b, a - c);
                dx.set(x, y, -libm::sinf(theta));
                dy.set(x, y, libm::cosf(theta));
                let diff = ((a - c) * (a - c) + 4.0 * b * b).sqrt();
                let coherence = if trace > 1e-12 { diff / trace } else { 0.0 };
                strength.set(x, y, (coherence * coherence).clamp(0.0, 1.0));
            }
        }
        Self { dx, dy, strength }
    }

    fn width(&self) -> u32 {
        self.dx.width()
    }

    fn height(&self) -> u32 {
        self.dx.height()
    }

    /// The direction and strength at a point given in field pixels. Directions are interpolated as
    /// a line field: neighbours are flipped to agree with the nearest before mixing.
    fn sample(&self, x: f32, y: f32) -> (P2, f32) {
        let (w, h) = (self.width(), self.height());
        let fx = (x - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (y - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (fx as u32, fy as u32);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let reference = [self.dx.get(x0, y0), self.dy.get(x0, y0)];
        let mut v = [0.0f32; 2];
        for (px, py, wt) in [
            (x0, y0, (1.0 - tx) * (1.0 - ty)),
            (x1, y0, tx * (1.0 - ty)),
            (x0, y1, (1.0 - tx) * ty),
            (x1, y1, tx * ty),
        ] {
            let d = [self.dx.get(px, py), self.dy.get(px, py)];
            let s = if d[0] * reference[0] + d[1] * reference[1] < 0.0 {
                -wt
            } else {
                wt
            };
            v[0] += d[0] * s;
            v[1] += d[1] * s;
        }
        let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
        let dir = if len > 1e-9 {
            [v[0] / len, v[1] / len]
        } else {
            [0.0, 0.0]
        };
        (dir, bilinear(&self.strength, x, y))
    }
}

/// A box blur of `radius`, as two running sums.
fn box_blur(plane: &Plane<f32>, radius: u32) -> Plane<f32> {
    if radius == 0 {
        return plane.clone();
    }
    let (w, h) = (plane.width() as usize, plane.height() as usize);
    let r = radius as usize;
    let pass = |src: &[f32], len: usize, stride: usize, lines: usize, step: usize| {
        let mut out = vec![0.0f32; src.len()];
        for line in 0..lines {
            let base = line * step;
            let mut sum = 0.0f64;
            let at = |i: isize| f64::from(src[base + (i.clamp(0, len as isize - 1) as usize) * stride]);
            for i in -(r as isize)..=(r as isize) {
                sum += at(i);
            }
            for i in 0..len {
                out[base + i * stride] = (sum / (2 * r + 1) as f64) as f32;
                sum += at(i as isize + r as isize + 1) - at(i as isize - r as isize);
            }
        }
        out
    };
    let horizontal = pass(plane.as_slice(), w, 1, h, w);
    let both = pass(&horizontal, h, w, w, 1);
    Plane::from_vec(plane.width(), plane.height(), both).expect("same size")
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowLineOptions {
    /// Line separation in the darkest tones, in pixels.
    pub min_separation: f32,
    /// Line separation in the lightest inked tones.
    pub max_separation: f32,
    /// A growing line stops this fraction of the separation from another (Jobard–Lefer's
    /// `d_test / d_sep`).
    pub test: f32,
    /// Integration step, in pixels.
    pub step: f32,
    /// Lines shorter than this are dropped.
    pub min_length: f32,
    /// The longest line, in pixels.
    pub max_length: f32,
    /// Tones at or above this are paper: lines stop there.
    pub white: f32,
    /// Lines stop where the field strength is below this.
    pub min_strength: f32,
    /// Make line width follow darkness, from `width.0` to `width.1`; `None` keeps the pen width.
    pub width: Option<(f32, f32)>,
}

impl Default for FlowLineOptions {
    fn default() -> Self {
        Self {
            min_separation: 3.0,
            max_separation: 12.0,
            test: 0.5,
            step: 1.0,
            min_length: 6.0,
            max_length: 4000.0,
            white: 0.95,
            min_strength: 0.0,
            width: None,
        }
    }
}

/// The owner of grid points from lines that were dropped: no longer obstacles.
const DEAD: u32 = u32::MAX;

struct Lines<'a> {
    tones: &'a Plane<f32>,
    field: &'a FlowField,
    options: &'a FlowLineOptions,
    /// Image pixels to field pixels.
    scale: [f32; 2],
    grid: Dynamic,
    /// The line each grid point belongs to.
    owner: Vec<u32>,
    /// Each grid point's step from its line's seed, negative going backward.
    index: Vec<i32>,
    /// Points of a line fewer steps apart than this are neighbours along it, not obstacles.
    behind: i32,
}

impl Lines<'_> {
    fn tone(&self, p: P2) -> f32 {
        bilinear(self.tones, p[0], p[1])
    }

    fn separation(&self, p: P2) -> f32 {
        let o = self.options;
        let t = (self.tone(p) / o.white.max(1e-3)).clamp(0.0, 1.0);
        o.min_separation + (o.max_separation - o.min_separation) * t
    }

    fn inside(&self, p: P2) -> bool {
        let (w, h) = (self.tones.width() as f32, self.tones.height() as f32);
        (0.0..w).contains(&p[0]) && (0.0..h).contains(&p[1])
    }

    /// The field direction at `p`, signed to agree with `prev`, or `None` where lines stop.
    fn direction(&self, p: P2, prev: P2) -> Option<P2> {
        let (d, s) = self.field.sample(p[0] * self.scale[0], p[1] * self.scale[1]);
        if s < self.options.min_strength || (d[0] == 0.0 && d[1] == 0.0) {
            return None;
        }
        Some(if d[0] * prev[0] + d[1] * prev[1] < 0.0 {
            [-d[0], -d[1]]
        } else {
            d
        })
    }

    /// Whether a point may go at `p`: inside, inked, and `factor · separation` clear of other
    /// lines and of the parts of its own line (`own`: line and step) more than `behind` steps away.
    fn free(&self, p: P2, factor: f32, own: Option<(u32, i32)>) -> bool {
        if !self.inside(p) || self.tone(p) >= self.options.white {
            return false;
        }
        let r = factor * self.separation(p);
        let (owner, index, behind) = (&self.owner, &self.index, self.behind);
        !self.grid.any_within(p, r, |i| {
            let o = owner[i as usize];
            match own {
                _ if o == DEAD => false,
                Some((line, at)) if o == line => (index[i as usize] - at).abs() > behind,
                _ => true,
            }
        })
    }

    fn push(&mut self, p: P2, line: u32, at: i32) {
        self.grid.push(p);
        self.owner.push(line);
        self.index.push(at);
    }

    /// Grows line `line` from `seed` along `start_dir`, numbering steps with `sign`.
    fn grow(&mut self, seed: P2, start_dir: P2, line: u32, sign: i32) -> Vec<P2> {
        let o = self.options;
        let h = o.step.max(0.1);
        let max_steps = (o.max_length / h).ceil() as i32;
        let mut points = vec![seed];
        let mut dir = start_dir;
        for k in 1..=max_steps {
            let p = *points.last().expect("seeded");
            let Some(d1) = self.direction(p, dir) else { break };
            let mid = [p[0] + d1[0] * h * 0.5, p[1] + d1[1] * h * 0.5];
            let Some(d2) = self.direction(mid, d1) else { break };
            let next = [p[0] + d2[0] * h, p[1] + d2[1] * h];
            if !self.free(next, o.test, Some((line, sign * k))) {
                break;
            }
            self.push(next, line, sign * k);
            points.push(next);
            dir = d2;
        }
        points
    }
}

/// Evenly spaced streamlines over `tones` (0 black to 1 white) along `field`. The field may have
/// another size; it is stretched over the picture.
pub fn flow_lines(
    tones: &Plane<f32>,
    field: &FlowField,
    options: &FlowLineOptions,
    cancel: &CancelToken,
) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as f32, tones.height() as f32);
    let empty = PathSet {
        width: w,
        height: h,
        ..PathSet::default()
    };
    if tones.is_empty() || field.dx.is_empty() {
        return Ok(empty);
    }
    let step = options.step.max(0.1);
    let mut lines = Lines {
        tones,
        field,
        options,
        scale: [field.width() as f32 / w, field.height() as f32 / h],
        grid: Dynamic::new(w, h, options.max_separation.max(options.min_separation).max(0.5)),
        owner: Vec::new(),
        index: Vec::new(),
        behind: ((options.max_separation * 2.0) / step).ceil() as i32 + 2,
    };
    let mut done: Vec<Vec<P2>> = Vec::new();
    // Lines to seed beside, oldest first, each with how far along its candidates the search is.
    let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
    // Coarse seeds in raster order start a new front wherever the queue has run dry.
    let lattice = options.max_separation.max(1.0);
    let (cols, rows) = ((w / lattice).ceil() as u32, (h / lattice).ceil() as u32);
    let mut lattice_seeds = (0..rows).flat_map(|y| (0..cols).map(move |x| (x, y)));
    let mut tries = 0u32;
    loop {
        tries += 1;
        if tries.is_multiple_of(64) {
            cancel.check()?;
        }
        let seed = if let Some((line, cursor)) = queue.front_mut() {
            match seed_beside(&lines, &done[*line], cursor) {
                Some(s) => s,
                None => {
                    queue.pop_front();
                    continue;
                }
            }
        } else {
            let Some((x, y)) = lattice_seeds.next() else { break };
            let p = [(x as f32 + 0.5) * lattice, (y as f32 + 0.5) * lattice];
            if !lines.free(p, 1.0, None) {
                continue;
            }
            p
        };
        let (d0, _) = field.sample(seed[0] * lines.scale[0], seed[1] * lines.scale[1]);
        if d0 == [0.0, 0.0] {
            continue;
        }
        let id = done.len() as u32;
        let first = lines.owner.len();
        lines.push(seed, id, 0);
        let forward = lines.grow(seed, d0, id, 1);
        let backward = lines.grow(seed, [-d0[0], -d0[1]], id, -1);
        let mut points: Vec<P2> = backward.into_iter().rev().collect();
        points.extend_from_slice(&forward[1..]);
        let length: f32 = points.windows(2).map(|s| crate::geom::dist(s[0], s[1])).sum();
        if length < options.min_length || points.len() < 2 {
            lines.owner[first..].fill(DEAD);
            continue;
        }
        done.push(points);
        queue.push_back((done.len() - 1, 0));
    }
    let paths = done
        .into_iter()
        .flat_map(|points| match options.width {
            None => vec![Path {
                points,
                closed: false,
                layer: 0,
                width: 0.0,
            }],
            Some(range) => split_by_width(&lines, points, range),
        })
        .collect();
    Ok(PathSet { paths, ..empty })
}

/// The next valid seed beside `line`, `separation` away on either side of one of its points,
/// starting at candidate `cursor` (two per point) and moving it past the one returned.
fn seed_beside(lines: &Lines<'_>, line: &[P2], cursor: &mut usize) -> Option<P2> {
    while *cursor < line.len() * 2 {
        let (i, side) = (*cursor / 2, if (*cursor).is_multiple_of(2) { 1.0f32 } else { -1.0 });
        *cursor += 1;
        let p = line[i];
        let q = line[(i + 1).min(line.len() - 1)];
        let r = line[i.saturating_sub(1)];
        let (tx, ty) = (q[0] - r[0], q[1] - r[1]);
        let len = (tx * tx + ty * ty).sqrt();
        if len <= 0.0 {
            continue;
        }
        let sep = lines.separation(p);
        let s = [p[0] - ty / len * sep * side, p[1] + tx / len * sep * side];
        if lines.free(s, 1.0, None) {
            return Some(s);
        }
    }
    None
}

/// Splits a line into runs of one width each, quantized to eight levels between `min` and `max`.
fn split_by_width(lines: &Lines<'_>, points: Vec<P2>, (min, max): (f32, f32)) -> Vec<Path> {
    const LEVELS: f32 = 8.0;
    let level = |p: P2| {
        let d = 1.0 - (lines.tone(p) / lines.options.white.max(1e-3)).clamp(0.0, 1.0);
        (d * LEVELS).round()
    };
    let mut out: Vec<Path> = Vec::new();
    let mut current: Vec<P2> = Vec::new();
    let mut current_level = f32::NAN;
    for p in points {
        let l = level(p);
        if l.to_bits() != current_level.to_bits() && !current.is_empty() {
            let last = *current.last().expect("not empty");
            out.push(Path {
                points: std::mem::take(&mut current),
                closed: false,
                layer: 0,
                width: min + (max - min) * current_level / LEVELS,
            });
            current.push(last);
        }
        current_level = l;
        current.push(p);
    }
    if current.len() > 1 {
        out.push(Path {
            points: current,
            closed: false,
            layer: 0,
            width: min + (max - min) * current_level / LEVELS,
        });
    }
    out.retain(|p| p.points.len() > 1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::dist2;

    fn min_gap(set: &PathSet) -> f32 {
        let mut best = f32::INFINITY;
        for (i, a) in set.paths.iter().enumerate() {
            for b in &set.paths[i + 1..] {
                for p in &a.points {
                    for q in &b.points {
                        best = best.min(dist2(*p, *q));
                    }
                }
            }
        }
        best.sqrt()
    }

    #[test]
    fn uniform_field_gives_parallel_evenly_spaced_lines() {
        let tones = Plane::new(80, 60, 0.0);
        let field = FlowField::uniform(80, 60, 0.0);
        let options = FlowLineOptions {
            min_separation: 5.0,
            max_separation: 5.0,
            ..FlowLineOptions::default()
        };
        let set = flow_lines(&tones, &field, &options, &CancelToken::never()).unwrap();
        // Horizontal lines 5 px apart: about 60 / 5 of them, each spanning the width.
        assert!((10..=13).contains(&set.paths.len()), "{}", set.paths.len());
        for p in &set.paths {
            let ys: Vec<f32> = p.points.iter().map(|q| q[1]).collect();
            assert!(ys.iter().all(|&y| (y - ys[0]).abs() < 1e-3));
            assert!(crate::geom::path_length(p) > 70.0);
        }
        assert!(min_gap(&set) >= 5.0 * 0.5 - 1e-3);
    }

    #[test]
    fn circles_follow_isophotes_and_stay_apart() {
        let (w, h) = (96u32, 96u32);
        let tones = Plane::from_fn(w, h, |x, y| {
            let (dx, dy) = (x as f32 - 48.0, y as f32 - 48.0);
            ((dx * dx + dy * dy).sqrt() / 70.0).min(0.9)
        });
        let field = FlowField::isophotes(&tones, 2);
        let options = FlowLineOptions {
            min_separation: 4.0,
            max_separation: 4.0,
            ..FlowLineOptions::default()
        };
        let set = flow_lines(&tones, &field, &options, &CancelToken::never()).unwrap();
        assert!(set.paths.len() > 4);
        // Points of a line stay at about one radius from the center: they go around, not out.
        let mut checked = 0;
        for p in set.paths.iter().filter(|p| p.points.len() > 20) {
            let r: Vec<f32> = p.points.iter().map(|q| (q[0] - 48.0).hypot(q[1] - 48.0)).collect();
            let (lo, hi) = r.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            if lo > 8.0 {
                assert!(hi - lo < 4.0, "radius {lo}..{hi}");
                checked += 1;
            }
        }
        assert!(checked > 2);
        assert!(min_gap(&set) >= 4.0 * 0.5 - 0.6);
    }

    #[test]
    fn flow_images_need_three_channels() {
        let gray = Image::new(Layout::Gray, dither_base::Transfer::Linear, vec![Plane::new(2, 2, 0.0)]).unwrap();
        assert!(FlowField::from_image(&gray).is_err());
    }
}
