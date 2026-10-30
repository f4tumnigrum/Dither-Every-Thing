//! k-means in OKLab with fixed centres, seeded by k-means++ (David Arthur and Sergei
//! Vassilvitskii, "k-means++: The Advantages of Careful Seeding", 2007).

use dither_base::{CancelToken, hash};
use dither_color::{Nearest, Rgb8, Space, linear_to_oklab, oklab_to_linear};

use crate::{Error, Histogram};

/// Iterations of Lloyd's algorithm at most; it usually settles sooner.
const ITERATIONS: usize = 32;

/// Above this many distinct colors, colors that agree to 5 bits per channel are clustered as one
/// weighted point at their mean, which bounds the work per iteration.
const MAX_POINTS: usize = 1 << 15;

/// Weighted points in OKLab.
pub(crate) struct Points {
    pub coords: Vec<[f32; 3]>,
    pub weights: Vec<f64>,
}

impl Points {
    pub fn new(histogram: &Histogram) -> Self {
        if histogram.len() <= MAX_POINTS {
            return Self {
                coords: histogram.colors.iter().map(|c| linear_to_oklab(c.linear())).collect(),
                weights: histogram.counts.iter().map(|&n| f64::from(n)).collect(),
            };
        }
        // The histogram is sorted by color, but 5-bit boxes interleave, so gather by box index.
        let mut sums = vec![([0f64; 3], 0f64); 1 << 15];
        for (c, n) in histogram.iter() {
            let i = usize::from(c.r >> 3) << 10 | usize::from(c.g >> 3) << 5 | usize::from(c.b >> 3);
            let p = linear_to_oklab(c.linear());
            let w = f64::from(n);
            for (sum, v) in sums[i].0.iter_mut().zip(p) {
                *sum += f64::from(v) * w;
            }
            sums[i].1 += w;
        }
        let (coords, weights) = sums
            .into_iter()
            .filter(|(_, w)| *w > 0.0)
            .map(|(s, w)| (s.map(|v| (v / w) as f32), w))
            .unzip();
        Self { coords, weights }
    }

    pub fn squared(a: [f32; 3], b: [f32; 3]) -> f64 {
        (0..3).map(|k| f64::from(a[k] - b[k]) * f64::from(a[k] - b[k])).sum()
    }
}

/// A uniform draw in `0..1` from a seed and a counter.
pub(crate) fn draw(seed: u64, n: u64) -> f64 {
    (hash::derive(seed, n) >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// The index whose cumulative weight first exceeds `target`; the last positive one if rounding
/// leaves `target` past the end.
pub(crate) fn pick(weights: impl Iterator<Item = f64>, target: f64) -> Option<usize> {
    let mut sum = 0.0;
    let mut last = None;
    for (i, w) in weights.enumerate() {
        if w > 0.0 {
            sum += w;
            last = Some(i);
            if sum > target {
                return Some(i);
            }
        }
    }
    last
}

/// Greedy k-means++ seeding: for each new centre, `2 + ln k` candidates are drawn with probability
/// proportional to weight times squared distance to the closest centre so far, and the one that
/// leaves the least total cost is kept (the variant Arthur and Vassilvitskii describe and
/// scikit-learn uses). The locked centres count as chosen.
pub(crate) fn seed_centres(points: &Points, locked: &[[f32; 3]], free: usize, seed: u64) -> Vec<[f32; 3]> {
    let tries = 2 + libm::log(free.max(1) as f64) as u64;
    let mut centres: Vec<[f32; 3]> = Vec::with_capacity(free);
    let mut closest: Vec<f64> = points
        .coords
        .iter()
        .map(|&p| {
            locked
                .iter()
                .map(|&c| Points::squared(p, c))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    for n in 0..free as u64 {
        let first = locked.is_empty() && centres.is_empty();
        let weights: Vec<f64> = if first {
            points.weights.clone()
        } else {
            points.weights.iter().zip(&closest).map(|(w, d)| w * d).collect()
        };
        let total: f64 = weights.iter().sum();
        if total <= 0.0 {
            // Every point sits on a centre: no more distinct centres to find.
            break;
        }
        let mut best: Option<(f64, usize, Vec<f64>)> = None;
        for t in 0..if first { 1 } else { tries } {
            let Some(candidate) = pick(weights.iter().copied(), draw(seed, n * 64 + t) * total) else {
                break;
            };
            let centre = points.coords[candidate];
            let after: Vec<f64> = closest
                .iter()
                .zip(&points.coords)
                .map(|(&d, &p)| d.min(Points::squared(p, centre)))
                .collect();
            let cost: f64 = after.iter().zip(&points.weights).map(|(d, w)| d * w).sum();
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, candidate, after));
            }
        }
        let Some((_, chosen, after)) = best else { break };
        centres.push(points.coords[chosen]);
        closest = after;
    }
    centres
}

/// Lloyd's algorithm from `centres`, with `locked` fixed in front of them. Returns the free
/// centres.
pub(crate) fn lloyd(
    points: &Points,
    locked: &[[f32; 3]],
    mut centres: Vec<[f32; 3]>,
    cancel: &CancelToken,
) -> Result<Vec<[f32; 3]>, Error> {
    let fixed = locked.len();
    let mut assignment = vec![usize::MAX; points.coords.len()];
    for _ in 0..ITERATIONS {
        cancel.check()?;
        let all: Vec<[f32; 3]> = locked.iter().chain(&centres).copied().collect();
        let nearest = Nearest::from_coords(Space::Oklab, all.clone());
        let mut changed = false;
        let mut sums = vec![([0f64; 3], 0f64); all.len()];
        for (i, &p) in points.coords.iter().enumerate() {
            let k = nearest.find(p);
            changed |= assignment[i] != k;
            assignment[i] = k;
            let w = points.weights[i];
            for (sum, v) in sums[k].0.iter_mut().zip(p) {
                *sum += f64::from(v) * w;
            }
            sums[k].1 += w;
        }
        if !changed {
            break;
        }
        for (j, centre) in centres.iter_mut().enumerate() {
            let (sum, w) = sums[fixed + j];
            if w > 0.0 {
                *centre = sum.map(|v| (v / w) as f32);
            }
        }
        // An empty cluster moves to the point that costs most where it is.
        for j in 0..centres.len() {
            if sums[fixed + j].1 > 0.0 {
                continue;
            }
            let all: Vec<[f32; 3]> = locked.iter().chain(&centres).copied().collect();
            let worst = points
                .coords
                .iter()
                .zip(&points.weights)
                .map(|(&p, &w)| w * all.iter().map(|&c| Points::squared(p, c)).fold(f64::INFINITY, f64::min))
                .enumerate()
                .fold(
                    (0, -1.0),
                    |best, (i, cost)| if cost > best.1 { (i, cost) } else { best },
                );
            if worst.1 > 0.0 {
                centres[j] = points.coords[worst.0];
            }
        }
    }
    Ok(centres)
}

/// `free` colors around the `locked` ones.
pub(super) fn kmeans(
    histogram: &Histogram,
    free: usize,
    locked: &[Rgb8],
    seed: u64,
    cancel: &CancelToken,
) -> Result<Vec<Rgb8>, Error> {
    let points = Points::new(histogram);
    let locked: Vec<[f32; 3]> = locked.iter().map(|c| linear_to_oklab(c.linear())).collect();
    let centres = seed_centres(&points, &locked, free, seed);
    let centres = lloyd(&points, &locked, centres, cancel)?;
    Ok(centres
        .into_iter()
        .map(|c| Rgb8::from_linear(oklab_to_linear(c)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_centres_pull_the_free_ones_elsewhere() {
        // Three clusters; black is locked, so the two free colors take the other two.
        let mut px = Vec::new();
        for i in 0..90u32 {
            px.push([Rgb8::new(2, 2, 2), Rgb8::new(250, 250, 250), Rgb8::new(250, 0, 0)][(i % 3) as usize]);
        }
        let histogram = Histogram::new(&px);
        let free = kmeans(&histogram, 2, &[Rgb8::BLACK], 9, &CancelToken::never()).unwrap();
        let mut hex: Vec<String> = free.iter().map(ToString::to_string).collect();
        hex.sort();
        assert_eq!(hex, ["#fa0000", "#fafafa"]);
    }

    #[test]
    fn seeds_change_the_start_not_the_size() {
        let px: Vec<Rgb8> = (0..2000u32)
            .map(|i| Rgb8::from_u32(i.wrapping_mul(2_654_435_761) >> 8))
            .collect();
        let histogram = Histogram::new(&px);
        let a = kmeans(&histogram, 16, &[], 1, &CancelToken::never()).unwrap();
        let b = kmeans(&histogram, 16, &[], 1, &CancelToken::never()).unwrap();
        let c = kmeans(&histogram, 16, &[], 2, &CancelToken::never()).unwrap();
        assert_eq!(a, b);
        assert_eq!((a.len(), c.len()), (16, 16));
        assert_ne!(a, c);
    }
}
