//! Nearest-glyph search by sum of squared differences (matcher 2).
//!
//! Small alphabets are searched exhaustively, eight glyphs at a time, stopping a group as soon as
//! its partial sums all exceed the best found. Large ones (thousands of CJK characters or mosaic
//! tiles) are indexed by principal components and a k-d tree searched best bin first (Beis &
//! Lowe, 1997). An orthonormal projection never lengthens a difference, so distances in the
//! projection bound the true ones from below: candidates that cannot win are skipped without
//! being compared in full, and only the limit on visited leaves makes the search approximate.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::fit::{Bank, LANES};

/// Samples summed between early-out checks.
const CHUNK: usize = 8;

/// The glyph of `bank` closest to `target` and the squared distance, searched exhaustively.
pub fn exhaustive(bank: &Bank, target: &[f32]) -> (usize, f32) {
    let n = bank.n;
    let mut best = (0usize, f32::INFINITY);
    let groups = bank.len().div_ceil(LANES);
    for g in 0..groups {
        let lanes = bank.lanes_of(g);
        let mut acc = [0.0f32; LANES];
        let mut done = 0;
        while done < n {
            let end = (done + CHUNK).min(n);
            for (l, &t) in lanes[done..end].iter().zip(&target[done..end]) {
                for j in 0..LANES {
                    let d = l[j] - t;
                    acc[j] += d * d;
                }
            }
            done = end;
            if acc.iter().all(|&a| a >= best.1) {
                break;
            }
        }
        if done < n {
            continue;
        }
        for (j, &a) in acc.iter().enumerate() {
            let k = g * LANES + j;
            if k < bank.len() && a < best.1 {
                best = (k, a);
            }
        }
    }
    best
}

/// The squared distance from `target` to glyph `k`, giving up past `cutoff`.
pub fn distance(bank: &Bank, k: usize, target: &[f32], cutoff: f32) -> f32 {
    let alpha = bank.alpha(k);
    let mut total = 0.0;
    for (a, t) in alpha.chunks(CHUNK).zip(target.chunks(CHUNK)) {
        total += a.iter().zip(t).map(|(a, t)| (a - t) * (a - t)).sum::<f32>();
        if total >= cutoff {
            return total;
        }
    }
    total
}

/// A principal-component index over a bank's glyphs.
#[derive(Debug, Clone)]
pub struct Index {
    dims: usize,
    mean: Vec<f32>,
    /// `dims` orthonormal axes of `n` values each.
    axes: Vec<f32>,
    /// Projected glyphs, `dims` each, in tree order.
    points: Vec<f32>,
    /// Bank index of each point in tree order.
    order: Vec<usize>,
    nodes: Vec<Node>,
}

#[derive(Debug, Clone, Copy)]
enum Node {
    Leaf {
        start: usize,
        end: usize,
    },
    Split {
        dim: usize,
        value: f32,
        low: usize,
        high: usize,
    },
}

const LEAF: usize = 8;

impl Index {
    /// Indexes `bank` on its `dims` leading principal components.
    pub fn new(bank: &Bank, dims: usize) -> Self {
        let n = bank.n;
        let k = bank.len();
        let dims = dims.clamp(1, n);
        let mut mean = vec![0.0f64; n];
        for g in 0..k {
            for (m, &v) in mean.iter_mut().zip(bank.alpha(g)) {
                *m += f64::from(v);
            }
        }
        for m in &mut mean {
            *m /= k.max(1) as f64;
        }
        let mut cov = vec![0.0f64; n * n];
        let mut centred = vec![0.0f64; n];
        for g in 0..k {
            for ((c, &v), m) in centred.iter_mut().zip(bank.alpha(g)).zip(&mean) {
                *c = f64::from(v) - m;
            }
            for i in 0..n {
                let ci = centred[i];
                if ci == 0.0 {
                    continue;
                }
                for j in i..n {
                    cov[i * n + j] += ci * centred[j];
                }
            }
        }
        for i in 0..n {
            for j in 0..i {
                cov[i * n + j] = cov[j * n + i];
            }
        }
        let axes = principal_axes(&cov, n, dims);
        let mean: Vec<f32> = mean.iter().map(|&m| m as f32).collect();
        let axes: Vec<f32> = axes.iter().map(|&a| a as f32).collect();
        let mut index = Self {
            dims,
            mean,
            axes,
            points: Vec::new(),
            order: (0..k).collect(),
            nodes: Vec::new(),
        };
        let mut projected = vec![0.0f32; k * dims];
        for g in 0..k {
            index.project(bank.alpha(g), &mut projected[g * dims..(g + 1) * dims]);
        }
        let mut order: Vec<usize> = (0..k).collect();
        index.nodes.push(Node::Leaf { start: 0, end: 0 });
        index.build(&projected, &mut order, 0, k, 0);
        index.points = order
            .iter()
            .flat_map(|&g| projected[g * dims..(g + 1) * dims].iter().copied())
            .collect();
        index.order = order;
        index
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    fn project(&self, x: &[f32], out: &mut [f32]) {
        for (d, o) in out.iter_mut().enumerate() {
            let axis = &self.axes[d * self.mean.len()..(d + 1) * self.mean.len()];
            *o = axis.iter().zip(x).zip(&self.mean).map(|((a, x), m)| a * (x - m)).sum();
        }
    }

    fn build(&mut self, points: &[f32], order: &mut [usize], start: usize, end: usize, node: usize) {
        let dims = self.dims;
        if end - start <= LEAF {
            self.nodes[node] = Node::Leaf { start, end };
            return;
        }
        let slice = &mut order[start..end];
        // Split the dimension of widest spread at its median.
        let dim = (0..dims)
            .max_by(|&a, &b| {
                let spread = |d: usize| {
                    let (lo, hi) = slice.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &g| {
                        let v = points[g * dims + d];
                        (lo.min(v), hi.max(v))
                    });
                    hi - lo
                };
                spread(a).total_cmp(&spread(b)).then(b.cmp(&a))
            })
            .unwrap_or(0);
        let mid = slice.len() / 2;
        slice.select_nth_unstable_by(mid, |&a, &b| {
            points[a * dims + dim]
                .total_cmp(&points[b * dims + dim])
                .then(a.cmp(&b))
        });
        let value = points[slice[mid] * dims + dim];
        let low = self.nodes.len();
        self.nodes.push(Node::Leaf { start: 0, end: 0 });
        let high = self.nodes.len();
        self.nodes.push(Node::Leaf { start: 0, end: 0 });
        self.nodes[node] = Node::Split { dim, value, low, high };
        self.build(points, order, start, start + mid, low);
        self.build(points, order, start + mid, end, high);
    }

    /// The glyph closest to `target` among those reached within `checks` leaves, and its exact
    /// squared distance.
    pub fn nearest(&self, bank: &Bank, target: &[f32], checks: usize, query: &mut Vec<f32>) -> (usize, f32) {
        query.resize(self.dims, 0.0);
        self.project(target, query);
        let mut best = (self.order[0], f32::INFINITY);
        let mut heap = BinaryHeap::new();
        heap.push(Reverse((0u32, 0usize)));
        let mut visited = 0;
        while let Some(Reverse((bound_bits, node))) = heap.pop() {
            if f32::from_bits(bound_bits) >= best.1 || visited >= checks.max(1) {
                break;
            }
            let mut node = node;
            let mut bound = f32::from_bits(bound_bits);
            loop {
                match self.nodes[node] {
                    Node::Split { dim, value, low, high } => {
                        let diff = query[dim] - value;
                        let (near, far) = if diff < 0.0 { (low, high) } else { (high, low) };
                        let far_bound = bound.max(diff * diff);
                        if far_bound < best.1 {
                            heap.push(Reverse((far_bound.to_bits(), far)));
                        }
                        node = near;
                        bound = bound.max(0.0);
                    }
                    Node::Leaf { start, end } => {
                        visited += 1;
                        for i in start..end {
                            let p = &self.points[i * self.dims..(i + 1) * self.dims];
                            let lower: f32 = p.iter().zip(query.iter()).map(|(a, b)| (a - b) * (a - b)).sum();
                            if lower >= best.1 {
                                continue;
                            }
                            let g = self.order[i];
                            let d = distance(bank, g, target, best.1);
                            if d < best.1 || (d <= best.1 && g < best.0) {
                                best = (g, d);
                            }
                        }
                        break;
                    }
                }
            }
        }
        best
    }
}

/// The `dims` leading eigenvectors of the symmetric `n × n` matrix `cov` by orthogonal (subspace)
/// iteration from a fixed start, each of `n` values, one after another.
fn principal_axes(cov: &[f64], n: usize, dims: usize) -> Vec<f64> {
    let mut v: Vec<f64> = (0..dims * n)
        .map(|i| {
            let (d, j) = (i / n, i % n);
            // A deterministic start that is not orthogonal to any axis in practice.
            if d == j % dims.max(1) {
                1.0
            } else {
                0.01 * ((i * 7919) % 101) as f64 / 101.0
            }
        })
        .collect();
    orthonormalize(&mut v, n, dims);
    let mut next = vec![0.0f64; dims * n];
    for _ in 0..60 {
        for d in 0..dims {
            let src = &v[d * n..(d + 1) * n];
            for i in 0..n {
                let row = &cov[i * n..(i + 1) * n];
                next[d * n + i] = row.iter().zip(src).map(|(a, b)| a * b).sum();
            }
        }
        std::mem::swap(&mut v, &mut next);
        orthonormalize(&mut v, n, dims);
    }
    v
}

/// Modified Gram–Schmidt over `dims` vectors of `n`; a vector that vanishes becomes a unit axis
/// orthogonal to the others.
fn orthonormalize(v: &mut [f64], n: usize, dims: usize) {
    for d in 0..dims {
        for e in 0..d {
            let dot: f64 = (0..n).map(|i| v[d * n + i] * v[e * n + i]).sum();
            for i in 0..n {
                v[d * n + i] -= dot * v[e * n + i];
            }
        }
        let norm: f64 = (0..n).map(|i| v[d * n + i] * v[d * n + i]).sum::<f64>().sqrt();
        if norm > 1e-12 {
            for i in 0..n {
                v[d * n + i] /= norm;
            }
        } else {
            for axis in 0..n {
                let mut candidate = vec![0.0; n];
                candidate[axis] = 1.0;
                for e in 0..d {
                    let dot = v[e * n + axis];
                    for i in 0..n {
                        candidate[i] -= dot * v[e * n + i];
                    }
                }
                let norm: f64 = candidate.iter().map(|c| c * c).sum::<f64>().sqrt();
                if norm > 1e-6 {
                    for i in 0..n {
                        v[d * n + i] = candidate[i] / norm;
                    }
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random_bank(k: usize, n: usize, seed: u64) -> Bank {
        let alpha = (0..k * n)
            .map(|i| dither_base::hash::to_unit(dither_base::hash::coord(seed, i as u32, 0, 0)))
            .collect();
        Bank::from_alpha((0..k).collect(), n, alpha)
    }

    fn brute(bank: &Bank, t: &[f32]) -> (usize, f32) {
        (0..bank.len())
            .map(|k| (k, distance(bank, k, t, f32::INFINITY)))
            .fold((0, f32::INFINITY), |a, b| if b.1 < a.1 { b } else { a })
    }

    #[test]
    fn exhaustive_search_with_early_out_is_exact() {
        let bank = random_bank(37, 20, 1);
        for q in 0..20 {
            let t: Vec<f32> = (0..20)
                .map(|i| dither_base::hash::to_unit(dither_base::hash::coord(2, i, q, 0)))
                .collect();
            let (k, d) = exhaustive(&bank, &t);
            let (bk, bd) = brute(&bank, &t);
            assert_eq!(k, bk);
            assert!((d - bd).abs() < 1e-4);
        }
    }

    #[test]
    fn the_index_is_exact_without_a_leaf_limit_and_close_with_one() {
        let bank = random_bank(600, 16, 3);
        let index = Index::new(&bank, 6);
        let mut query = Vec::new();
        let mut agree = 0;
        for q in 0..50 {
            // Queries near glyphs, as cells near some character are.
            let base = bank.alpha(q * 11).to_vec();
            let t: Vec<f32> = base
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    v + 0.1 * (dither_base::hash::to_unit(dither_base::hash::coord(4, i as u32, q as u32, 0)) - 0.5)
                })
                .collect();
            let exact = brute(&bank, &t);
            let (k, d) = index.nearest(&bank, &t, usize::MAX, &mut query);
            assert_eq!(k, exact.0);
            assert!((d - exact.1).abs() < 1e-4);
            if index.nearest(&bank, &t, 8, &mut query).0 == exact.0 {
                agree += 1;
            }
        }
        assert!(agree >= 40, "{agree}");
    }
}
