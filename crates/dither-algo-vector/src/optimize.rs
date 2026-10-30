//! Path optimization for plotters: merging paths that touch, Ramer–Douglas–Peucker simplification
//! (Ramer 1972; Douglas and Peucker 1973), and ordering to cut the pen-up travel between paths.
//!
//! Ordering treats each path as a city with two ends that may be drawn either way: a
//! nearest-neighbour order from the home position, then 2-opt over the order, where reversing a
//! run of paths also flips each of them so the travel inside the run is unchanged. Closed paths
//! are finally rotated to start at the vertex nearest their neighbours. Each pen layer is ordered
//! on its own, layers in index order, since a plotter draws one pen at a time.

use dither_base::{Path, PathSet};

use crate::geom::{P2, dist2, dist64, ends, segment_distance};
use crate::grid::Grid;

/// Where the pen starts and returns to between layers.
const HOME: P2 = [0.0, 0.0];

/// The pen-up travel of `set` as ordered: from home to the first path, between paths, and from
/// home again whenever the layer changes.
pub fn travel(set: &PathSet) -> f64 {
    let mut total = 0.0;
    let mut at = HOME;
    let mut layer = None;
    for path in &set.paths {
        if path.points.is_empty() {
            continue;
        }
        if layer != Some(path.layer) {
            at = HOME;
            layer = Some(path.layer);
        }
        let (start, end) = ends(path);
        total += dist64(at, start);
        at = end;
    }
    total
}

/// Ramer–Douglas–Peucker on one polyline: no dropped point is farther than `epsilon` from the
/// simplified line, and both ends stay.
pub(crate) fn rdp(points: &[P2], epsilon: f32) -> Vec<P2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let eps = f64::from(epsilon.max(0.0));
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (mut far, mut far_d) = (a, -1.0f64);
        for (i, &p) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = segment_distance(p, points[a], points[b]);
            if d > far_d {
                far_d = d;
                far = i;
            }
        }
        if far_d > eps {
            keep[far] = true;
            stack.push((a, far));
            stack.push((far, b));
        }
    }
    points.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect()
}

/// Drops points that lie within `tolerance` of the line through their neighbours.
pub(crate) fn drop_collinear(points: &[P2], tolerance: f32) -> Vec<P2> {
    rdp(points, tolerance)
}

/// One path simplified: open paths keep both ends; closed paths are split at the vertex farthest
/// from the first and keep at least a triangle.
fn simplify_path(path: &Path, epsilon: f32) -> Path {
    let points = if path.closed && path.points.len() > 3 {
        let first = path.points[0];
        let far = path
            .points
            .iter()
            .enumerate()
            .max_by(|a, b| dist2(first, *a.1).total_cmp(&dist2(first, *b.1)).then(b.0.cmp(&a.0)))
            .map_or(0, |(i, _)| i);
        let mut a = rdp(&path.points[..=far], epsilon);
        let mut ring: Vec<P2> = path.points[far..].to_vec();
        ring.push(first);
        let b = rdp(&ring, epsilon);
        a.pop();
        a.extend_from_slice(&b[..b.len() - 1]);
        if a.len() < 3 { path.points.clone() } else { a }
    } else {
        rdp(&path.points, epsilon)
    };
    Path { points, ..path.clone() }
}

/// Every path simplified with Ramer–Douglas–Peucker at `epsilon`.
pub fn simplify(set: &PathSet, epsilon: f32) -> PathSet {
    PathSet {
        paths: set.paths.iter().map(|p| simplify_path(p, epsilon)).collect(),
        ..set.clone()
    }
}

/// Joins open paths of the same layer and width whose ends lie within `tolerance`, reversing
/// them as needed, and closes paths whose own ends meet.
pub fn merge(set: &PathSet, tolerance: f32) -> PathSet {
    let tol = tolerance.max(0.0);
    let open: Vec<usize> = (0..set.paths.len())
        .filter(|&i| !set.paths[i].closed && set.paths[i].points.len() >= 2)
        .collect();
    let mut endpoints = Vec::with_capacity(open.len() * 2);
    for &i in &open {
        let p = &set.paths[i].points;
        endpoints.push(p[0]);
        endpoints.push(p[p.len() - 1]);
    }
    let mut grid = Grid::new(&endpoints, 2.0);
    let mut used = vec![false; open.len()];
    let same = |a: &Path, b: &Path| a.layer == b.layer && a.width.to_bits() == b.width.to_bits();
    let mut merged: Vec<Option<Path>> = set
        .paths
        .iter()
        .map(|p| (p.closed || p.points.len() < 2).then(|| p.clone()))
        .collect();
    for (k, &i) in open.iter().enumerate() {
        if used[k] {
            continue;
        }
        used[k] = true;
        grid.remove(2 * k as u32);
        grid.remove(2 * k as u32 + 1);
        let base = &set.paths[i];
        let mut chain: Vec<P2> = base.points.clone();
        for at_end in [true, false] {
            loop {
                let tip = if at_end { chain[chain.len() - 1] } else { chain[0] };
                let mut best: Option<(f32, u32)> = None;
                grid.within(tip, tol, |e, d| {
                    let q = (e / 2) as usize;
                    if !used[q] && same(base, &set.paths[open[q]]) && best.is_none_or(|b| (d, e) < b) {
                        best = Some((d, e));
                    }
                });
                let Some((_, e)) = best else { break };
                let q = (e / 2) as usize;
                used[q] = true;
                grid.remove(2 * q as u32);
                grid.remove(2 * q as u32 + 1);
                let mut other = set.paths[open[q]].points.clone();
                // Orient `other` so the matching end touches the tip.
                let matched_start = e % 2 == 0;
                if at_end {
                    if !matched_start {
                        other.reverse();
                    }
                    chain.extend_from_slice(&other[1..]);
                } else {
                    if matched_start {
                        other.reverse();
                    }
                    other.pop();
                    other.extend_from_slice(&chain);
                    chain = other;
                }
            }
        }
        let closes = chain.len() > 3 && dist2(chain[0], chain[chain.len() - 1]) <= tol * tol;
        if closes {
            chain.pop();
        }
        merged[i] = Some(Path {
            points: chain,
            closed: closes,
            ..base.clone()
        });
    }
    PathSet {
        paths: merged.into_iter().flatten().collect(),
        ..set.clone()
    }
}

/// A path in an order: which path and whether it is drawn backwards.
#[derive(Debug, Clone, Copy)]
struct Visit {
    path: u32,
    flipped: bool,
}

struct Order<'a> {
    /// Each path's start and end; closed paths start and end at their first point.
    ends: &'a [(P2, P2)],
    seq: Vec<Visit>,
}

impl Order<'_> {
    fn entry(&self, k: usize) -> P2 {
        let v = self.seq[k];
        let (s, e) = self.ends[v.path as usize];
        if v.flipped { e } else { s }
    }

    fn exit(&self, k: usize) -> P2 {
        let v = self.seq[k];
        let (s, e) = self.ends[v.path as usize];
        if v.flipped { s } else { e }
    }

    fn travel(&self) -> f64 {
        (0..self.seq.len().saturating_sub(1))
            .map(|k| dist64(self.exit(k), self.entry(k + 1)))
            .sum()
    }

    /// The gain of reversing and flipping positions `i + 1 ..= j`.
    fn gain(&self, i: usize, j: usize) -> f64 {
        let last = self.seq.len() - 1;
        let mut removed = dist64(self.exit(i), self.entry(i + 1));
        let mut added = dist64(self.exit(i), self.exit(j));
        if j < last {
            removed += dist64(self.exit(j), self.entry(j + 1));
            added += dist64(self.entry(i + 1), self.entry(j + 1));
        }
        removed - added
    }

    fn apply(&mut self, i: usize, j: usize, pos: &mut [u32]) {
        self.seq[i + 1..=j].reverse();
        for k in i + 1..=j {
            self.seq[k].flipped = !self.seq[k].flipped;
            pos[self.seq[k].path as usize] = k as u32;
        }
    }
}

/// Orders the paths of one layer (indices into `paths`) from home; returns them oriented.
fn order_layer(paths: &[Path], members: &[usize], passes: u32) -> Vec<Path> {
    // City 0 is home: a zero-length path that never moves.
    let mut ends_list = vec![(HOME, HOME)];
    ends_list.extend(members.iter().map(|&i| ends(&paths[i])));
    let n = ends_list.len();
    let mut endpoints = Vec::with_capacity(n * 2);
    for &(s, e) in &ends_list {
        endpoints.push(s);
        endpoints.push(e);
    }
    let mut grid = Grid::new(&endpoints, 2.0);
    // Nearest neighbour from home.
    let mut seq = vec![Visit {
        path: 0,
        flipped: false,
    }];
    grid.remove(0);
    grid.remove(1);
    let mut at = HOME;
    while let Some((e, _)) = grid.nearest(at, |_| true) {
        let path = e / 2;
        let flipped = e % 2 == 1;
        grid.remove(2 * path);
        grid.remove(2 * path + 1);
        seq.push(Visit { path, flipped });
        let (s, end) = ends_list[path as usize];
        at = if flipped { s } else { end };
    }
    let mut order = Order { ends: &ends_list, seq };
    if passes > 0 && n > 3 {
        two_opt_order(&mut order, &endpoints, passes);
    }
    // Rotate closed paths to the vertex that best joins their neighbours.
    let mut out: Vec<Path> = Vec::with_capacity(members.len());
    let mut prev = HOME;
    for k in 1..order.seq.len() {
        let v = order.seq[k];
        let mut path = paths[members[v.path as usize - 1]].clone();
        if v.flipped {
            path.points.reverse();
        }
        if path.closed && path.points.len() > 2 {
            let next = (k + 1 < order.seq.len()).then(|| order.entry(k + 1));
            let cost = |p: P2| dist64(prev, p) + next.map_or(0.0, |q| dist64(p, q));
            let best = (0..path.points.len())
                .min_by(|&a, &b| cost(path.points[a]).total_cmp(&cost(path.points[b])).then(a.cmp(&b)))
                .unwrap_or(0);
            path.points.rotate_left(best);
        }
        prev = ends(&path).1;
        out.push(path);
    }
    out
}

/// 2-opt over the order with neighbour lists on path ends: a move creates an exit–exit or an
/// entry–entry joint, so it is tried only between ends that are near each other.
fn two_opt_order(order: &mut Order<'_>, endpoints: &[P2], passes: u32) {
    const K: usize = 8;
    let grid = Grid::new(endpoints, 2.0);
    let n = order.seq.len();
    let mut neigh = vec![Vec::new(); endpoints.len()];
    let mut found = Vec::new();
    for (e, &p) in endpoints.iter().enumerate() {
        grid.k_nearest(p, K + 1, None, &mut found);
        neigh[e] = found
            .iter()
            .map(|&(_, i)| i)
            .filter(|&i| i / 2 != e as u32 / 2)
            .take(K)
            .collect();
    }
    let mut pos = vec![0u32; n];
    for (k, v) in order.seq.iter().enumerate() {
        pos[v.path as usize] = k as u32;
    }
    let end_id = |v: Visit, exit: bool| 2 * v.path + u32::from(exit != v.flipped);
    for _ in 0..passes {
        let mut improved = false;
        for a in 0..n {
            for exit_side in [true, false] {
                if !exit_side && a == 0 {
                    continue;
                }
                let me = end_id(order.seq[a], exit_side);
                for &other in &neigh[me as usize] {
                    let b = pos[(other / 2) as usize] as usize;
                    if b == 0 || b == a {
                        continue;
                    }
                    // The candidate end must be the matching side of its path.
                    if end_id(order.seq[b], exit_side) != other {
                        continue;
                    }
                    let (i, j) = if exit_side {
                        (a.min(b), a.max(b))
                    } else {
                        (a.min(b) - 1, a.max(b) - 1)
                    };
                    if j <= i {
                        continue;
                    }
                    if order.gain(i, j) > 1e-9 {
                        order.apply(i, j, &mut pos);
                        improved = true;
                        break;
                    }
                }
            }
        }
        if !improved {
            break;
        }
    }
    debug_assert!(order.travel().is_finite());
}

/// The paths reordered (and flipped) to cut pen-up travel, layer by layer in index order. `passes`
/// bounds the 2-opt sweeps; 0 keeps the nearest-neighbour order.
pub fn order(set: &PathSet, passes: u32) -> PathSet {
    let mut layers: Vec<u16> = set.paths.iter().map(|p| p.layer).collect();
    layers.sort_unstable();
    layers.dedup();
    let mut paths = Vec::with_capacity(set.paths.len());
    for layer in layers {
        let members: Vec<usize> = (0..set.paths.len())
            .filter(|&i| set.paths[i].layer == layer && !set.paths[i].points.is_empty())
            .collect();
        paths.extend(order_layer(&set.paths, &members, passes));
    }
    PathSet { paths, ..set.clone() }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptimizeOptions {
    /// Join paths whose ends are this close; negative skips merging.
    pub merge: f32,
    /// Ramer–Douglas–Peucker tolerance; 0 skips simplifying.
    pub simplify: f32,
    /// Reorder paths to cut pen-up travel.
    pub reorder: bool,
    /// 2-opt sweeps over the order.
    pub passes: u32,
}

impl Default for OptimizeOptions {
    fn default() -> Self {
        Self {
            merge: 0.5,
            simplify: 0.1,
            reorder: true,
            passes: 8,
        }
    }
}

/// What [`optimize`] changed.
#[derive(Debug, Clone, PartialEq)]
pub struct OptimizeReport {
    pub paths_before: usize,
    pub paths_after: usize,
    pub points_before: usize,
    pub points_after: usize,
    /// Pen-up travel before and after, in the set's units.
    pub travel_before: f64,
    pub travel_after: f64,
}

impl OptimizeReport {
    pub fn travel_saved(&self) -> f64 {
        self.travel_before - self.travel_after
    }
}

/// Merge, simplify and reorder, in that order.
pub fn optimize(set: &PathSet, options: &OptimizeOptions) -> (PathSet, OptimizeReport) {
    let points = |s: &PathSet| s.paths.iter().map(|p| p.points.len()).sum();
    let mut out = if options.merge >= 0.0 {
        merge(set, options.merge)
    } else {
        set.clone()
    };
    if options.simplify > 0.0 {
        out = simplify(&out, options.simplify);
    }
    if options.reorder {
        out = order(&out, options.passes);
    }
    let report = OptimizeReport {
        paths_before: set.paths.len(),
        paths_after: out.paths.len(),
        points_before: points(set),
        points_after: points(&out),
        travel_before: travel(set),
        travel_after: travel(&out),
    };
    (out, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Stream;

    fn line(points: &[P2]) -> Path {
        Path {
            points: points.to_vec(),
            ..Path::default()
        }
    }

    #[test]
    fn rdp_keeps_ends_and_respects_epsilon() {
        let mut s = Stream::new(2);
        let points: Vec<P2> = (0..400)
            .map(|i| {
                let x = i as f32 * 0.25;
                [x, 10.0 * libm::sinf(x * 0.1) + (s.unit() - 0.5) * 0.4]
            })
            .collect();
        for eps in [0.05f32, 0.3, 1.0, 4.0] {
            let out = rdp(&points, eps);
            assert_eq!(out[0], points[0]);
            assert_eq!(out[out.len() - 1], points[points.len() - 1]);
            assert!(out.len() < points.len());
            // Every original point lies within epsilon of the simplified polyline.
            for &p in &points {
                let d = out
                    .windows(2)
                    .map(|w| segment_distance(p, w[0], w[1]))
                    .fold(f64::INFINITY, f64::min);
                assert!(d <= f64::from(eps) + 1e-6, "eps {eps}: {d}");
            }
        }
        // Straight lines collapse to their ends.
        let straight: Vec<P2> = (0..10).map(|i| [i as f32, 2.0 * i as f32]).collect();
        assert_eq!(rdp(&straight, 0.01), vec![[0.0, 0.0], [9.0, 18.0]]);
    }

    #[test]
    fn merging_joins_touching_paths_in_either_direction() {
        let set = PathSet {
            paths: vec![
                line(&[[0.0, 0.0], [1.0, 0.0]]),
                line(&[[2.0, 0.0], [1.0, 0.0]]),
                line(&[[2.0, 0.0], [2.0, 1.0]]),
                line(&[[9.0, 9.0], [8.0, 8.0]]),
                line(&[[2.0, 1.0], [0.0, 0.0]]),
            ],
            ..PathSet::default()
        };
        let out = merge(&set, 0.01);
        assert_eq!(out.paths.len(), 2);
        let ring = out.paths.iter().find(|p| p.closed).expect("a closed ring");
        assert_eq!(ring.points.len(), 4);
        assert!((out.length() - set.length()).abs() < 1e-6);
    }

    #[test]
    fn ordering_cuts_travel_and_keeps_every_path() {
        let mut s = Stream::new(8);
        let paths: Vec<Path> = (0..300)
            .map(|_| {
                let (x, y) = (s.unit() * 500.0, s.unit() * 500.0);
                line(&[[x, y], [x + 3.0, y + 1.0]])
            })
            .collect();
        let set = PathSet {
            paths,
            ..PathSet::default()
        };
        let nn = order(&set, 0);
        let best = order(&set, 10);
        assert_eq!(best.paths.len(), set.paths.len());
        assert!((best.length() - set.length()).abs() < 1e-3);
        let (before, nn, after) = (travel(&set), travel(&nn), travel(&best));
        assert!(nn < before * 0.25, "{before} → {nn}");
        assert!(after <= nn + 1e-6, "{nn} → {after}");
        let (_, report) = optimize(&set, &OptimizeOptions::default());
        assert!(report.travel_saved() > 0.0);
        assert!((report.travel_before - before).abs() < 1e-9);
    }

    #[test]
    fn layers_stay_together_in_index_order() {
        let set = PathSet {
            paths: vec![
                Path {
                    layer: 1,
                    ..line(&[[5.0, 5.0], [6.0, 5.0]])
                },
                line(&[[50.0, 5.0], [60.0, 5.0]]),
                Path {
                    layer: 1,
                    ..line(&[[1.0, 1.0], [2.0, 1.0]])
                },
            ],
            ..PathSet::default()
        };
        let out = order(&set, 4);
        let layers: Vec<u16> = out.paths.iter().map(|p| p.layer).collect();
        assert_eq!(layers, vec![0, 1, 1]);
        assert_eq!(out.paths[1].points[0], [1.0, 1.0]);
    }
}
