//! A grid of attribute cells over an image, and choosing colors for one cell.

use dither_base::Plane;

use super::cost::{PairTable, point};

/// Most samples a cell contributes to choosing colors; larger cells are sampled on a grid.
const SAMPLES: u32 = 64;

/// Cells of `cell[0] × cell[1]` pixels over a `width × height` image; edge cells may be smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Grid {
    pub width: u32,
    pub height: u32,
    pub cell: [u32; 2],
    pub columns: u32,
    pub rows: u32,
}

impl Grid {
    pub fn new(width: u32, height: u32, cell: [u32; 2]) -> Self {
        Self {
            width,
            height,
            cell,
            columns: width.div_ceil(cell[0]),
            rows: height.div_ceil(cell[1]),
        }
    }

    pub fn len(&self) -> usize {
        self.columns as usize * self.rows as usize
    }

    /// The cell holding pixel `(x, y)`.
    #[inline]
    pub fn cell_of(&self, x: u32, y: u32) -> usize {
        (y / self.cell[1]) as usize * self.columns as usize + (x / self.cell[0]) as usize
    }

    /// The pixel bounds `[x0, y0, x1, y1)` of cell `i`.
    pub fn bounds(&self, i: usize) -> [u32; 4] {
        let (cx, cy) = ((i % self.columns as usize) as u32, (i / self.columns as usize) as u32);
        let (x0, y0) = (cx * self.cell[0], cy * self.cell[1]);
        [
            x0,
            y0,
            (x0 + self.cell[0]).min(self.width),
            (y0 + self.cell[1]).min(self.height),
        ]
    }

    /// Every pixel of cell `i`, row by row.
    pub fn pixels(&self, input: [&Plane<f32>; 3], i: usize) -> Vec<[f32; 3]> {
        self.sample(input, i, 1)
    }

    /// Up to [`SAMPLES`] pixels of cell `i` on a regular grid.
    pub fn samples(&self, input: [&Plane<f32>; 3], i: usize) -> Vec<[f32; 3]> {
        let [x0, y0, x1, y1] = self.bounds(i);
        let area = (x1 - x0) * (y1 - y0);
        let mut step = 1;
        while area.div_ceil(step * step) > SAMPLES {
            step += 1;
        }
        self.sample(input, i, step)
    }

    fn sample(&self, input: [&Plane<f32>; 3], i: usize, step: u32) -> Vec<[f32; 3]> {
        let [x0, y0, x1, y1] = self.bounds(i);
        let mut out = Vec::new();
        for y in (y0..y1).step_by(step as usize) {
            let rows = input.map(|p| p.row(y));
            for x in (x0..x1).step_by(step as usize) {
                out.push(rows.map(|r| r[x as usize]));
            }
        }
        out
    }
}

/// `among` ordered by how many samples each is the nearest of, most first; ties by closeness to the
/// samples' mean, then by position.
pub(super) fn ranked(samples: &[[f32; 3]], coords: &[[f32; 3]], among: &[usize]) -> Vec<usize> {
    let mut counts = vec![0u32; among.len()];
    let mut mean = [0f64; 3];
    for &p in samples {
        let mut best = (0, f32::INFINITY);
        for (k, &i) in among.iter().enumerate() {
            let d = point(p, coords[i]);
            if d < best.1 {
                best = (k, d);
            }
        }
        counts[best.0] += 1;
        (0..3).for_each(|c| mean[c] += f64::from(p[c]));
    }
    let n = samples.len().max(1) as f64;
    let mean = mean.map(|v| (v / n) as f32);
    let mut order: Vec<usize> = (0..among.len()).collect();
    order.sort_by(|&a, &b| {
        counts[b]
            .cmp(&counts[a])
            .then(point(mean, coords[among[a]]).total_cmp(&point(mean, coords[among[b]])))
            .then(a.cmp(&b))
    });
    order.into_iter().map(|k| among[k]).collect()
}

/// Calls `f` with every `k`-subset of `0..n` in lexicographic order.
pub(super) fn combinations(n: usize, k: usize, mut f: impl FnMut(&[usize])) {
    if k > n {
        return;
    }
    let mut pick: Vec<usize> = (0..k).collect();
    loop {
        f(&pick);
        // The rightmost position that can still move right.
        let Some(i) = (0..k).rev().find(|&i| pick[i] < n - k + i) else {
            return;
        };
        pick[i] += 1;
        for j in i + 1..k {
            pick[j] = pick[j - 1] + 1;
        }
    }
}

/// The best `k` of `candidates` (palette indices) to show `samples` with alongside `shared`, by
/// trying every combination: the first cheapest in lexicographic order. Fewer than `k` candidates
/// are all taken. Returns the chosen candidates in candidate order and the cost.
pub(super) fn best_subset(
    samples: &[[f32; 3]],
    coords: &[[f32; 3]],
    shared: &[usize],
    candidates: &[usize],
    k: usize,
) -> (Vec<usize>, f64) {
    let colors: Vec<[f32; 3]> = shared.iter().chain(candidates).map(|&i| coords[i]).collect();
    let table = PairTable::new(samples, &colors);
    let k = k.min(candidates.len());
    let base: Vec<usize> = (0..shared.len()).collect();
    let mut best: (Vec<usize>, f64) = (Vec::new(), f64::INFINITY);
    let mut members = base.clone();
    combinations(candidates.len(), k, |pick| {
        members.truncate(base.len());
        members.extend(pick.iter().map(|&p| shared.len() + p));
        let cost = table.cost(&members);
        if cost < best.1 {
            best = (pick.iter().map(|&p| candidates[p]).collect(), cost);
        }
    });
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_cover_the_image() {
        let grid = Grid::new(20, 10, [8, 8]);
        assert_eq!((grid.columns, grid.rows, grid.len()), (3, 2, 6));
        assert_eq!(grid.bounds(2), [16, 0, 20, 8]);
        assert_eq!(grid.bounds(5), [16, 8, 20, 10]);
        assert_eq!(grid.cell_of(19, 9), 5);
        let plane = Plane::from_fn(32, 32, |x, y| (x + y) as f32);
        let big = Grid::new(32, 32, [16, 16]);
        assert_eq!(big.samples([&plane, &plane, &plane], 0).len(), 64);
        assert_eq!(big.pixels([&plane, &plane, &plane], 3).len(), 256);
    }

    #[test]
    fn combinations_in_order() {
        let mut seen = Vec::new();
        combinations(4, 2, |p| seen.push(p.to_vec()));
        assert_eq!(seen, [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]]);
        let mut count = 0;
        combinations(16, 3, |_| count += 1);
        assert_eq!(count, 560);
        combinations(2, 3, |_| panic!("no 3-subsets of 2"));
    }

    #[test]
    fn picks_the_colors_a_cell_uses() {
        let coords = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0; 3]];
        let samples = [[0.95, 0.0, 0.0], [0.0, 0.0, 0.9], [0.9, 0.0, 0.1]];
        let (chosen, _) = best_subset(&samples, &coords, &[], &[0, 1, 2, 3, 4], 2);
        assert_eq!(chosen, [1, 3]);
        let ranked = ranked(&samples, &coords, &[0, 1, 2, 3, 4]);
        assert_eq!(&ranked[..2], [1, 3]);
    }
}
