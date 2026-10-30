//! Blue-noise threshold matrices by Ulichney's void-and-cluster method (1993).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use dither_base::hash;

use crate::Matrix;

/// The Gaussian that measures how crowded a pixel's neighbourhood is. Ulichney uses 1.5.
const SIGMA: f64 = 1.5;

/// Generated matrices by size and seed.
type Cache = Mutex<HashMap<(u32, u64), Arc<Matrix>>>;

static CACHE: LazyLock<Cache> = LazyLock::new(Mutex::default);

/// A tileable `size`×`size` blue-noise matrix for `seed`, generated once and cached.
///
/// Generation takes time proportional to `size⁴`: about a millisecond at 32, a second at 128.
///
/// # Panics
/// If `size` is outside `4..=128`.
pub fn blue_noise(size: u32, seed: u64) -> Arc<Matrix> {
    assert!((4..=128).contains(&size), "blue noise size {size}");
    let key = (size, seed);
    if let Some(found) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return found.clone();
    }
    let matrix = Arc::new(Matrix::from_ranks(size, size, &void_and_cluster(size as usize, seed)));
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert(matrix)
        .clone()
}

struct Field {
    n: usize,
    kernel: Vec<f64>,
    energy: Vec<f64>,
    on: Vec<bool>,
}

impl Field {
    fn new(n: usize) -> Self {
        let wrap = |d: usize| d.min(n - d) as f64;
        let kernel = (0..n * n)
            .map(|i| {
                let (dx, dy) = (wrap(i % n), wrap(i / n));
                libm::exp(-(dx * dx + dy * dy) / (2.0 * SIGMA * SIGMA))
            })
            .collect();
        Self {
            n,
            kernel,
            energy: vec![0.0; n * n],
            on: vec![false; n * n],
        }
    }

    /// Turns pixel `p` on or off and updates every pixel's energy, wrapping around the edges.
    fn set(&mut self, p: usize, on: bool) {
        self.on[p] = on;
        let sign = if on { 1.0 } else { -1.0 };
        let (n, px, py) = (self.n, p % self.n, p / self.n);
        for qy in 0..n {
            let dy = (qy + n - py) % n;
            let kernel = &self.kernel[dy * n..][..n];
            let row = &mut self.energy[qy * n..][..n];
            // Row offsets qx - px, wrapped: the run from px on, then the run before it.
            for (e, k) in row[px..].iter_mut().zip(&kernel[..n - px]) {
                *e += sign * k;
            }
            for (e, k) in row[..px].iter_mut().zip(&kernel[n - px..]) {
                *e += sign * k;
            }
        }
    }

    /// The tightest cluster: the lit pixel with the most energy. Ties go to the lowest index.
    fn tightest(&self) -> usize {
        let mut best = (usize::MAX, f64::NEG_INFINITY);
        for (i, (&e, &on)) in self.energy.iter().zip(&self.on).enumerate() {
            if on && e > best.1 {
                best = (i, e);
            }
        }
        best.0
    }

    /// The largest void: the dark pixel with the least energy. Ties go to the lowest index.
    fn largest_void(&self) -> usize {
        let mut best = (usize::MAX, f64::INFINITY);
        for (i, (&e, &on)) in self.energy.iter().zip(&self.on).enumerate() {
            if !on && e < best.1 {
                best = (i, e);
            }
        }
        best.0
    }
}

fn void_and_cluster(n: usize, seed: u64) -> Vec<u32> {
    let len = n * n;
    let mut field = Field::new(n);

    // A random start with a tenth of the pixels lit, picked by hash so it depends only on the seed.
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by_key(|&i| hash::coord(seed, (i % n) as u32, (i / n) as u32, 0));
    let lit = (len / 10).max(1);
    for &p in &order[..lit] {
        field.set(p, true);
    }

    // Move the tightest cluster into the largest void until that changes nothing.
    for _ in 0..len {
        let cluster = field.tightest();
        field.set(cluster, false);
        let void = field.largest_void();
        field.set(void, true);
        if void == cluster {
            break;
        }
    }

    let mut ranks = vec![0u32; len];
    // Phase 1: take the start pattern apart, tightest cluster first, for the ranks below it.
    let mut down = Field {
        n,
        kernel: field.kernel.clone(),
        energy: field.energy.clone(),
        on: field.on.clone(),
    };
    for rank in (0..lit).rev() {
        let cluster = down.tightest();
        down.set(cluster, false);
        ranks[cluster] = rank as u32;
    }
    // Phases 2 and 3: fill the largest void, for the ranks above it. Past half, Ulichney looks for the
    // tightest cluster of dark pixels instead; on a torus that is the same pixel as the largest void.
    for rank in lit..len {
        let void = field.largest_void();
        field.set(void, true);
        ranks[void] = rank as u32;
    }
    ranks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_cached_and_seeded() {
        let a = blue_noise(16, 1);
        assert!(Arc::ptr_eq(&a, &blue_noise(16, 1)));
        assert_ne!(a.thresholds(), blue_noise(16, 2).thresholds());
    }

    #[test]
    fn low_ranks_spread_out() {
        // The first eighth of the pixels to light up should keep apart: no two of them adjacent.
        let n = 32u32;
        let matrix = blue_noise(n, 0);
        let first: Vec<(u32, u32)> = (0..n * n)
            .filter(|&i| u32::from(matrix.at(i % n, i / n)) < 65536 / 8)
            .map(|i| (i % n, i / n))
            .collect();
        assert_eq!(first.len() as u32, n * n / 8);
        for &(x, y) in &first {
            for (dx, dy) in [(1, 0), (0, 1)] {
                let neighbour = ((x + dx) % n, (y + dy) % n);
                assert!(!first.contains(&neighbour), "{x},{y} touches {neighbour:?}");
            }
        }
    }
}
