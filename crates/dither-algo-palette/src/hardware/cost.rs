//! What a set of colors costs a cell, allowing for dithering between them.

/// How much of a dithered mix's own variance counts as error. A pattern of two colors looks like
/// their mix from a distance but not up close: 0 would treat any mix as perfect, 1 as no better
/// than the nearer color. A quarter prefers pairs of close colors without giving up mixing.
pub(super) const MIX: f32 = 0.25;

#[inline]
pub(super) fn point(p: [f32; 3], a: [f32; 3]) -> f32 {
    let (d0, d1, d2) = (p[0] - a[0], p[1] - a[1], p[2] - a[2]);
    d0 * d0 + d1 * d1 + d2 * d2
}

/// The least cost of showing `p` as a dithered mix of `a` and `b`: over mixes `t` from 0 (all `a`)
/// to 1 (all `b`), the squared distance to the mix plus [`MIX`] times the pattern's variance
/// `t(1 − t)|b − a|²`. Never more than [`point`] to either color.
#[inline]
pub(super) fn pair(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let span = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let base = point(p, a);
    if span <= 0.0 {
        return base;
    }
    let along = (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2];
    // f(t) = base + t(MIX·span − 2·along) + t²·span·(1 − MIX), least at t*.
    let t = ((2.0 * along - MIX * span) / (2.0 * span * (1.0 - MIX))).clamp(0.0, 1.0);
    (base + t * (MIX * span - 2.0 * along) + t * t * span * (1.0 - MIX)).max(0.0)
}

/// The cost of a cell's pixels under a set of colors: for each pixel the cheapest color or pair,
/// summed in pixel order.
pub(super) fn subset(pixels: &[[f32; 3]], colors: &[[f32; 3]]) -> f64 {
    let mut total = 0.0;
    for &p in pixels {
        let mut best = f32::INFINITY;
        for (i, &a) in colors.iter().enumerate() {
            best = best.min(point(p, a));
            for &b in &colors[i + 1..] {
                best = best.min(pair(p, a, b));
            }
        }
        total += f64::from(best);
    }
    total
}

/// The pair costs of every pixel of a cell against every pair of some colors, so that many subsets
/// of those colors can be scored by lookups.
pub(super) struct PairTable {
    colors: usize,
    pairs: usize,
    /// Pixel-major: for each pixel, the costs of `(i, j)` for `i <= j` in row order.
    costs: Vec<f32>,
}

impl PairTable {
    pub fn new(pixels: &[[f32; 3]], colors: &[[f32; 3]]) -> Self {
        let n = colors.len();
        let pairs = n * (n + 1) / 2;
        let mut costs = Vec::with_capacity(pixels.len() * pairs);
        for &p in pixels {
            for i in 0..n {
                costs.push(point(p, colors[i]));
                for j in i + 1..n {
                    costs.push(pair(p, colors[i], colors[j]));
                }
            }
        }
        Self {
            colors: n,
            pairs,
            costs,
        }
    }

    /// Where the pair `i <= j` sits in a pixel's row: after the `n + (n − 1) + … + (n − i + 1)`
    /// entries of the rows before it.
    fn index(&self, i: usize, j: usize) -> usize {
        i * self.colors - i * i.saturating_sub(1) / 2 + (j - i)
    }

    /// The cost of the cell under the colors `members` (indices into the table's colors).
    pub fn cost(&self, members: &[usize]) -> f64 {
        let mut slots = [0usize; 16];
        let mut used = 0;
        for (k, &i) in members.iter().enumerate() {
            for &j in &members[k..] {
                slots[used] = self.index(i.min(j), i.max(j));
                used += 1;
            }
        }
        let slots = &slots[..used];
        let mut total = 0.0;
        for row in self.costs.chunks_exact(self.pairs.max(1)) {
            let best = slots.iter().map(|&s| row[s]).fold(f32::INFINITY, f32::min);
            total += f64::from(best);
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_cost_is_never_worse_than_either_end() {
        let (a, b) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        for i in 0..=20 {
            let p = [i as f32 / 20.0, 0.1, 0.0];
            let c = pair(p, a, b);
            assert!(c <= point(p, a) + 1e-6 && c <= point(p, b) + 1e-6);
        }
        // The midpoint costs the pattern's weighted variance and the off-line distance.
        let mid = pair([0.5, 0.0, 0.0], a, b);
        assert!((mid - MIX * 0.25).abs() < 1e-6, "{mid}");
    }

    #[test]
    fn table_matches_direct_costs() {
        let pixels = [[0.1, 0.2, 0.3], [0.9, 0.1, 0.0], [0.5, 0.5, 0.5]];
        let colors = [[0.0; 3], [1.0, 0.0, 0.0], [0.5, 0.5, 0.6], [0.2, 0.2, 0.2]];
        let table = PairTable::new(&pixels, &colors);
        for members in [&[0usize][..], &[1, 3], &[0, 2, 3], &[0, 1, 2, 3], &[3, 1]] {
            let direct: Vec<[f32; 3]> = members.iter().map(|&i| colors[i]).collect();
            assert!(
                (table.cost(members) - subset(&pixels, &direct)).abs() < 1e-9,
                "{members:?}"
            );
        }
    }
}
