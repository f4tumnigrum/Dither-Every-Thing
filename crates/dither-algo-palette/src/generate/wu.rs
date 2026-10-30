//! Wu's color quantizer (Xiaolin Wu, "Efficient Statistical Computations for Optimal Color
//! Quantization", Graphics Gems II, 1991).
//!
//! The colors go into a 32×32×32 histogram whose cumulative moments give the count, sum and sum of
//! squares of any box in constant time. Starting from the whole cube, the box with the largest
//! variance is split where the two halves leave the least squared error, until there are enough
//! boxes. Each box gives the mean of the 8-bit colors in it.

use std::ops::{Add, Sub};

use dither_color::Rgb8;

use crate::Histogram;

/// 32 levels per channel, plus a zero row and column so the cumulative sums need no edge cases.
const SIDE: usize = 33;

#[inline]
fn at(r: usize, g: usize, b: usize) -> usize {
    (r * SIDE + g) * SIDE + b
}

/// A box of histogram cells: lower bounds exclusive, upper bounds inclusive, as Wu writes them.
#[derive(Debug, Clone, Copy, Default)]
struct Cube {
    low: [usize; 3],
    high: [usize; 3],
}

impl Cube {
    fn cells(&self) -> usize {
        (0..3).map(|k| self.high[k] - self.low[k]).product()
    }
}

/// The cumulative moments: pixel count, channel sums and the sum of squared magnitudes.
struct Moments {
    weight: Vec<i64>,
    red: Vec<i64>,
    green: Vec<i64>,
    blue: Vec<i64>,
    squares: Vec<f64>,
}

/// Sums of the moments over a box.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    weight: i64,
    red: i64,
    green: i64,
    blue: i64,
}

impl Sums {
    fn minus(self, other: Self) -> Self {
        Self {
            weight: self.weight - other.weight,
            red: self.red - other.red,
            green: self.green - other.green,
            blue: self.blue - other.blue,
        }
    }

    /// The sum of squared channel sums over the weight: what a split tries to maximise.
    fn spread(self) -> f64 {
        let (r, g, b) = (self.red as f64, self.green as f64, self.blue as f64);
        (r * r + g * g + b * b) / self.weight as f64
    }
}

/// A moment summed over a box by inclusion and exclusion.
fn volume<T: Copy + Add<Output = T> + Sub<Output = T>>(cube: &Cube, m: &[T]) -> T {
    let ([r0, g0, b0], [r1, g1, b1]) = (cube.low, cube.high);
    m[at(r1, g1, b1)] - m[at(r1, g1, b0)] - m[at(r1, g0, b1)] + m[at(r1, g0, b0)] - m[at(r0, g1, b1)]
        + m[at(r0, g1, b0)]
        + m[at(r0, g0, b1)]
        - m[at(r0, g0, b0)]
}

/// A moment summed over the part of a box below `position` along `axis`.
fn below<T: Copy + Add<Output = T> + Sub<Output = T>>(cube: &Cube, axis: usize, position: usize, m: &[T]) -> T {
    let mut part = *cube;
    part.high[axis] = position;
    volume(&part, m)
}

impl Moments {
    fn new(histogram: &Histogram) -> Self {
        let n = SIDE * SIDE * SIDE;
        let mut m = Self {
            weight: vec![0; n],
            red: vec![0; n],
            green: vec![0; n],
            blue: vec![0; n],
            squares: vec![0.0; n],
        };
        for (c, count) in histogram.iter() {
            let i = at(
                usize::from(c.r >> 3) + 1,
                usize::from(c.g >> 3) + 1,
                usize::from(c.b >> 3) + 1,
            );
            let count = i64::from(count);
            let (r, g, b) = (i64::from(c.r), i64::from(c.g), i64::from(c.b));
            m.weight[i] += count;
            m.red[i] += r * count;
            m.green[i] += g * count;
            m.blue[i] += b * count;
            m.squares[i] += (r * r + g * g + b * b) as f64 * count as f64;
        }
        // Cumulative sums along each axis in turn give, at every cell, the sum over the box from
        // the origin to it.
        for axis in 0..3 {
            let stride = [SIDE * SIDE, SIDE, 1][axis];
            for i in 0..n {
                let coordinate = i / stride % SIDE;
                if coordinate > 0 {
                    m.weight[i] += m.weight[i - stride];
                    m.red[i] += m.red[i - stride];
                    m.green[i] += m.green[i - stride];
                    m.blue[i] += m.blue[i - stride];
                    m.squares[i] += m.squares[i - stride];
                }
            }
        }
        m
    }

    fn sums(&self, cube: &Cube) -> Sums {
        Sums {
            weight: volume(cube, &self.weight),
            red: volume(cube, &self.red),
            green: volume(cube, &self.green),
            blue: volume(cube, &self.blue),
        }
    }

    fn sums_below(&self, cube: &Cube, axis: usize, position: usize) -> Sums {
        Sums {
            weight: below(cube, axis, position, &self.weight),
            red: below(cube, axis, position, &self.red),
            green: below(cube, axis, position, &self.green),
            blue: below(cube, axis, position, &self.blue),
        }
    }

    /// The summed squared error of a box around its mean.
    fn variance(&self, cube: &Cube) -> f64 {
        let sums = self.sums(cube);
        if sums.weight == 0 {
            return 0.0;
        }
        volume(cube, &self.squares) - sums.spread()
    }

    /// The best place to split `cube` along `axis`, with its score, if any split leaves pixels on
    /// both sides.
    fn best_cut(&self, cube: &Cube, axis: usize, whole: Sums) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for position in cube.low[axis] + 1..cube.high[axis] {
            let half = self.sums_below(cube, axis, position);
            let rest = whole.minus(half);
            if half.weight == 0 || rest.weight == 0 {
                continue;
            }
            let score = half.spread() + rest.spread();
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, position));
            }
        }
        best
    }

    /// Splits `cube` in two, or returns `None` when it cannot be split.
    fn cut(&self, cube: &Cube) -> Option<(Cube, Cube)> {
        let whole = self.sums(cube);
        let mut best: Option<(f64, usize, usize)> = None;
        for axis in 0..3 {
            if let Some((score, position)) = self.best_cut(cube, axis, whole)
                && best.is_none_or(|(s, _, _)| score > s)
            {
                best = Some((score, axis, position));
            }
        }
        let (_, axis, position) = best?;
        let (mut first, mut second) = (*cube, *cube);
        first.high[axis] = position;
        second.low[axis] = position;
        Some((first, second))
    }
}

/// Up to `count` colors by Wu's method; fewer when the image has fewer occupied 5-bit cells.
pub(super) fn wu(histogram: &Histogram, count: usize) -> Vec<Rgb8> {
    let moments = Moments::new(histogram);
    let mut cubes = vec![Cube {
        low: [0; 3],
        high: [SIDE - 1; 3],
    }];
    let mut variances = vec![0.0f64];
    let mut next = 0;
    while cubes.len() < count {
        match moments.cut(&cubes[next]) {
            Some((first, second)) => {
                let score = |c: &Cube| if c.cells() > 1 { moments.variance(c) } else { 0.0 };
                variances[next] = score(&first);
                cubes[next] = first;
                variances.push(score(&second));
                cubes.push(second);
            }
            None => variances[next] = 0.0,
        }
        // The box with the most variance next; the first of equals.
        let (index, &variance) =
            variances.iter().enumerate().fold(
                (0, &f64::NEG_INFINITY),
                |best, item| if item.1 > best.1 { item } else { best },
            );
        if variance <= 0.0 {
            break;
        }
        next = index;
    }
    cubes
        .iter()
        .filter_map(|cube| {
            let sums = moments.sums(cube);
            (sums.weight > 0).then(|| {
                let w = sums.weight;
                let channel = |s: i64| ((s + w / 2) / w) as u8;
                Rgb8::new(channel(sums.red), channel(sums.green), channel(sums.blue))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_until_the_count_or_the_cells_run_out() {
        let px: Vec<Rgb8> = (0..64u32)
            .map(|i| Rgb8::new((i * 4) as u8, 0, 255 - (i * 4) as u8))
            .collect();
        let histogram = Histogram::new(&px);
        assert_eq!(wu(&histogram, 8).len(), 8);
        // 64 colors in 32 occupied cells: no more than 32 boxes.
        assert_eq!(wu(&histogram, 64).len(), 32);
        // A single cell cannot split.
        let one = Histogram::new(&[Rgb8::new(1, 1, 1), Rgb8::new(2, 2, 2)]);
        assert_eq!(wu(&one, 4), [Rgb8::new(2, 2, 2)]);
    }
}
