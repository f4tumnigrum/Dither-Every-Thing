//! Uniform bucket grids for nearest-point queries.
//!
//! [`Grid`] holds a fixed set of points and lets them be removed (nearest-neighbour tours, path
//! ordering); [`Dynamic`] grows as points are accepted (Poisson disks, streamlines). Queries visit
//! cells in a fixed order and break ties by the lower index, so results never depend on how the
//! points were bucketed.

use crate::geom::{P2, dist2};

/// A fixed set of points in cells, each cell's live points first so removal is O(1).
#[derive(Debug, Clone)]
pub(crate) struct Grid {
    origin: P2,
    cell: f32,
    cols: usize,
    rows: usize,
    /// Where each cell's slots start in `items`; `cols × rows + 1` entries.
    start: Vec<u32>,
    /// How many of each cell's slots are live.
    live: Vec<u32>,
    /// Point indices grouped by cell.
    items: Vec<u32>,
    /// Each point's slot in `items`.
    slot: Vec<u32>,
    /// Each point's cell.
    home: Vec<u32>,
    pos: Vec<P2>,
}

impl Grid {
    /// A grid over `points` with about `per_cell` points in each cell.
    pub(crate) fn new(points: &[P2], per_cell: f32) -> Self {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in points {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        if points.is_empty() {
            (lo, hi) = ([0.0; 2], [1.0; 2]);
        }
        let (w, h) = ((hi[0] - lo[0]).max(1e-3), (hi[1] - lo[1]).max(1e-3));
        let cells = (points.len() as f32 / per_cell.max(0.1)).max(1.0);
        let cell = (w * h / cells).sqrt().max(w.max(h) / 4096.0).max(1e-3);
        Self::with_cell(points, lo, cell, (w / cell) as usize + 1, (h / cell) as usize + 1)
    }

    fn with_cell(points: &[P2], origin: P2, cell: f32, cols: usize, rows: usize) -> Self {
        let mut grid = Self {
            origin,
            cell,
            cols,
            rows,
            start: vec![0; cols * rows + 1],
            live: vec![0; cols * rows],
            items: vec![0; points.len()],
            slot: vec![0; points.len()],
            home: vec![0; points.len()],
            pos: points.to_vec(),
        };
        for (i, &p) in points.iter().enumerate() {
            let (cx, cy) = grid.cell_of(p);
            let c = cy * cols + cx;
            grid.home[i] = c as u32;
            grid.live[c] += 1;
        }
        let mut total = 0;
        for c in 0..cols * rows {
            grid.start[c] = total;
            total += grid.live[c];
        }
        grid.start[cols * rows] = total;
        let mut fill = grid.start.clone();
        for i in 0..points.len() {
            let c = grid.home[i] as usize;
            grid.items[fill[c] as usize] = i as u32;
            grid.slot[i] = fill[c];
            fill[c] += 1;
        }
        grid
    }

    pub(crate) fn len(&self) -> usize {
        self.pos.len()
    }

    pub(crate) fn pos(&self, i: u32) -> P2 {
        self.pos[i as usize]
    }

    fn cell_of(&self, p: P2) -> (usize, usize) {
        let cx = ((p[0] - self.origin[0]) / self.cell).max(0.0) as usize;
        let cy = ((p[1] - self.origin[1]) / self.cell).max(0.0) as usize;
        (cx.min(self.cols - 1), cy.min(self.rows - 1))
    }

    /// Takes point `i` out of every later query.
    pub(crate) fn remove(&mut self, i: u32) {
        let c = self.home[i as usize] as usize;
        let slot = self.slot[i as usize];
        let live = self.live[c];
        let end = self.start[c] + live;
        if live == 0 || slot >= end {
            return;
        }
        let last = end - 1;
        let other = self.items[last as usize];
        self.items.swap(slot as usize, last as usize);
        self.slot[other as usize] = slot;
        self.slot[i as usize] = last;
        self.live[c] -= 1;
    }

    fn cell_items(&self, cx: usize, cy: usize) -> &[u32] {
        let c = cy * self.cols + cx;
        let s = self.start[c] as usize;
        &self.items[s..s + self.live[c] as usize]
    }

    /// The distance from `p` to the nearest cell outside the ring of radius `r` around `(cx, cy)`,
    /// or infinity once the ring covers the whole grid.
    fn outside(&self, p: P2, (cx, cy): (usize, usize), r: usize) -> f32 {
        let mut bound = f32::INFINITY;
        if cx > r {
            bound = bound.min(p[0] - (self.origin[0] + (cx - r) as f32 * self.cell));
        }
        if cx + r + 1 < self.cols {
            bound = bound.min(self.origin[0] + (cx + r + 1) as f32 * self.cell - p[0]);
        }
        if cy > r {
            bound = bound.min(p[1] - (self.origin[1] + (cy - r) as f32 * self.cell));
        }
        if cy + r + 1 < self.rows {
            bound = bound.min(self.origin[1] + (cy + r + 1) as f32 * self.cell - p[1]);
        }
        bound.max(0.0)
    }

    fn ring(&self, (cx, cy): (usize, usize), r: usize, mut f: impl FnMut(&[u32])) {
        let (x0, x1) = (cx.saturating_sub(r), (cx + r).min(self.cols - 1));
        let (y0, y1) = (cy.saturating_sub(r), (cy + r).min(self.rows - 1));
        for y in y0..=y1 {
            let edge_row = y + r == cy || y == cy + r;
            if edge_row {
                for x in x0..=x1 {
                    f(self.cell_items(x, y));
                }
            } else {
                if cx >= r {
                    f(self.cell_items(cx - r, y));
                }
                if r > 0 && cx + r < self.cols {
                    f(self.cell_items(cx + r, y));
                }
            }
        }
    }

    /// The nearest live point to `p` that `accept` takes, with its squared distance.
    pub(crate) fn nearest(&self, p: P2, mut accept: impl FnMut(u32) -> bool) -> Option<(u32, f32)> {
        let center = self.cell_of(p);
        let mut best: Option<(u32, f32)> = None;
        let max_r = self.cols.max(self.rows);
        for r in 0..=max_r {
            self.ring(center, r, |items| {
                for &i in items {
                    let d = dist2(p, self.pos[i as usize]);
                    let better = match best {
                        None => true,
                        Some((bi, bd)) => (d, i) < (bd, bi),
                    };
                    if better && accept(i) {
                        best = Some((i, d));
                    }
                }
            });
            let bound = self.outside(p, center, r);
            if bound.is_infinite() {
                break;
            }
            if let Some((_, d)) = best
                && d <= bound * bound
            {
                break;
            }
        }
        best
    }

    /// Up to `k` nearest live points other than `skip`, nearest first, as `(squared distance, index)`.
    pub(crate) fn k_nearest(&self, p: P2, k: usize, skip: Option<u32>, out: &mut Vec<(f32, u32)>) {
        out.clear();
        if k == 0 {
            return;
        }
        let center = self.cell_of(p);
        let max_r = self.cols.max(self.rows);
        for r in 0..=max_r {
            self.ring(center, r, |items| {
                for &i in items {
                    if Some(i) == skip {
                        continue;
                    }
                    let d = dist2(p, self.pos[i as usize]);
                    if out.len() == k && (d, i) >= out[k - 1] {
                        continue;
                    }
                    let at = out.partition_point(|e| *e < (d, i));
                    out.insert(at, (d, i));
                    out.truncate(k);
                }
            });
            let bound = self.outside(p, center, r);
            if bound.is_infinite() || (out.len() == k && out[k - 1].0 <= bound * bound) {
                break;
            }
        }
    }

    /// Calls `f(index, squared distance)` for every live point within `radius` of `p`.
    pub(crate) fn within(&self, p: P2, radius: f32, mut f: impl FnMut(u32, f32)) {
        let r2 = radius * radius;
        let (x0, y0) = self.cell_of([p[0] - radius, p[1] - radius]);
        let (x1, y1) = self.cell_of([p[0] + radius, p[1] + radius]);
        for y in y0..=y1 {
            for x in x0..=x1 {
                for &i in self.cell_items(x, y) {
                    let d = dist2(p, self.pos[i as usize]);
                    if d <= r2 {
                        f(i, d);
                    }
                }
            }
        }
    }
}

/// A grid that points are added to, each cell a linked list (newest first).
#[derive(Debug, Clone)]
pub(crate) struct Dynamic {
    cell: f32,
    cols: usize,
    rows: usize,
    head: Vec<u32>,
    next: Vec<u32>,
    pos: Vec<P2>,
}

const NONE: u32 = u32::MAX;

impl Dynamic {
    /// A grid over `0..width × 0..height` with cells of side `cell`.
    pub(crate) fn new(width: f32, height: f32, cell: f32) -> Self {
        let cell = cell.max(width.max(height) / 8192.0).max(1e-3);
        let cols = (width / cell) as usize + 1;
        let rows = (height / cell) as usize + 1;
        Self {
            cell,
            cols,
            rows,
            head: vec![NONE; cols * rows],
            next: Vec::new(),
            pos: Vec::new(),
        }
    }

    fn cell_of(&self, p: P2) -> (usize, usize) {
        let cx = (p[0] / self.cell).max(0.0) as usize;
        let cy = (p[1] / self.cell).max(0.0) as usize;
        (cx.min(self.cols - 1), cy.min(self.rows - 1))
    }

    /// Adds a point and returns its index.
    pub(crate) fn push(&mut self, p: P2) -> u32 {
        let (cx, cy) = self.cell_of(p);
        let c = cy * self.cols + cx;
        let i = self.pos.len() as u32;
        self.pos.push(p);
        self.next.push(self.head[c]);
        self.head[c] = i;
        i
    }

    /// Whether any point within `radius` of `p` passes `matters`.
    pub(crate) fn any_within(&self, p: P2, radius: f32, mut matters: impl FnMut(u32) -> bool) -> bool {
        let r2 = radius * radius;
        let (x0, y0) = self.cell_of([p[0] - radius, p[1] - radius]);
        let (x1, y1) = self.cell_of([p[0] + radius, p[1] + radius]);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let mut i = self.head[y * self.cols + x];
                while i != NONE {
                    if dist2(p, self.pos[i as usize]) < r2 && matters(i) {
                        return true;
                    }
                    i = self.next[i as usize];
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Stream;

    fn cloud(n: usize, seed: u64) -> Vec<P2> {
        let mut s = Stream::new(seed);
        (0..n).map(|_| [s.unit() * 300.0, s.unit() * 120.0]).collect()
    }

    fn brute(points: &[P2], p: P2, alive: &[bool]) -> Option<(u32, f32)> {
        let mut best: Option<(u32, f32)> = None;
        for (i, &q) in points.iter().enumerate() {
            if !alive[i] {
                continue;
            }
            let d = dist2(p, q);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i as u32, d));
            }
        }
        best
    }

    #[test]
    fn nearest_matches_brute_force_with_removals_and_far_queries() {
        let points = cloud(500, 1);
        let mut grid = Grid::new(&points, 2.0);
        let mut alive = vec![true; points.len()];
        let queries = cloud(200, 2);
        for (n, &q) in queries.iter().enumerate() {
            let q = if n % 5 == 0 {
                [q[0] * 3.0 - 400.0, q[1] - 300.0]
            } else {
                q
            };
            let got = grid.nearest(q, |_| true).map(|(_, d)| d);
            let want = brute(&points, q, &alive).map(|(_, d)| d);
            assert_eq!(got, want, "query {q:?}");
            if let Some((i, _)) = grid.nearest(q, |_| true) {
                grid.remove(i);
                alive[i as usize] = false;
            }
        }
    }

    #[test]
    fn k_nearest_is_sorted_and_exact() {
        let points = cloud(400, 3);
        let grid = Grid::new(&points, 1.0);
        let mut out = Vec::new();
        for &q in &cloud(50, 4) {
            grid.k_nearest(q, 6, None, &mut out);
            let mut all: Vec<(f32, u32)> = points
                .iter()
                .enumerate()
                .map(|(i, &p)| (dist2(q, p), i as u32))
                .collect();
            all.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert_eq!(out, all[..6].to_vec());
        }
    }

    #[test]
    fn dynamic_finds_close_points_only() {
        let mut grid = Dynamic::new(100.0, 100.0, 5.0);
        grid.push([10.0, 10.0]);
        grid.push([50.0, 50.0]);
        assert!(grid.any_within([12.0, 11.0], 3.0, |_| true));
        assert!(!grid.any_within([20.0, 20.0], 3.0, |_| true));
        assert!(!grid.any_within([51.0, 50.0], 3.0, |i| i == 0));
    }
}
