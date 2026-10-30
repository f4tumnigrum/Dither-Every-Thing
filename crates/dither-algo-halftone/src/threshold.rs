//! Thresholds from the image itself: local (adaptive) thresholds for line art and documents, and
//! Otsu's automatic threshold.
//!
//! Local statistics come from integral images of 16-bit codes summed in integers, so every
//! window's sum is exact: a tile given a halo as wide as the window's radius gives exactly the
//! whole image's result there.

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane, Rect};

use crate::ToneRamp;
use crate::tone::code;

/// How a local threshold follows the neighbourhood's statistics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Local {
    /// Light where the pixel is above the local mean minus `offset` (a tone, `0..1`).
    Mean { offset: f32 },
    /// Sauvola & Pietikäinen (2000): `T = m · (1 + k · (s / r − 1))`, with the local mean `m`,
    /// standard deviation `s` and the deviation's range `r` (0.5 for tones in `0..1`). Flat
    /// areas fall to the light side; text keeps its strokes.
    Sauvola { k: f32, range: f32 },
    /// Bradley & Roth (2007): dark where the pixel is more than `t` below the local mean, a
    /// fraction. Fast and robust to uneven light.
    Bradley { t: f32 },
}

/// An adaptive threshold over a square window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adaptive {
    pub local: Local,
    /// The window reaches this many pixels each way; windows shrink at the image's edges.
    pub radius: u32,
}

impl Adaptive {
    /// The halo a tile needs around it to match the whole image.
    pub fn halo(&self) -> u32 {
        self.radius
    }
}

/// Integral images of codes and squared codes, one row and column larger than the input.
struct Integral {
    width: usize,
    sum: Vec<u64>,
    squares: Vec<u64>,
}

impl Integral {
    fn new(input: &Plane<f32>, squares: bool, cancel: &CancelToken) -> Result<Self, Cancelled> {
        let (w, h) = (input.width() as usize, input.height() as usize);
        let stride = w + 1;
        let mut sum = vec![0u64; stride * (h + 1)];
        let mut sq = if squares {
            vec![0u64; stride * (h + 1)]
        } else {
            Vec::new()
        };
        for y in 0..h {
            if y % 64 == 0 {
                cancel.check()?;
            }
            let (mut row, mut row_sq) = (0u64, 0u64);
            for (x, &v) in input.row(y as u32).iter().enumerate() {
                let c = u64::from(code(v));
                row += c;
                sum[(y + 1) * stride + x + 1] = sum[y * stride + x + 1] + row;
                if squares {
                    row_sq += c * c;
                    sq[(y + 1) * stride + x + 1] = sq[y * stride + x + 1] + row_sq;
                }
            }
        }
        Ok(Self {
            width: stride,
            sum,
            squares: sq,
        })
    }

    /// The sum over `x0..x1 × y0..y1` of `table`.
    #[inline]
    fn area(&self, table: &[u64], x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
        let s = self.width;
        table[y1 * s + x1] + table[y0 * s + x0] - table[y0 * s + x1] - table[y1 * s + x0]
    }
}

/// Splits each pixel of `region` (in `input`'s coordinates) between the darkest and the lightest
/// level of `ramp` by a threshold from its neighbourhood in `input`. Pass the whole image, or a tile
/// with a [`Adaptive::halo`] around `region` (clipped at the image's edges), for the same result.
///
/// # Panics
/// If `region` is not inside `input`.
pub fn adaptive_threshold(
    input: &Plane<f32>,
    ramp: &ToneRamp,
    a: &Adaptive,
    region: Rect,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let ends = [ramp.palette_index(0), ramp.palette_index(ramp.len() - 1)];
    adaptive_levels(input, ends, a, region, cancel)
}

/// [`adaptive_threshold`] to the palette indices `[dark, light]`.
pub(crate) fn adaptive_levels(
    input: &Plane<f32>,
    [dark, light]: [u8; 2],
    a: &Adaptive,
    region: Rect,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    assert!(input.rect().contains(&region), "region outside the input");
    let integral = Integral::new(input, matches!(a.local, Local::Sauvola { .. }), cancel)?;
    let (w, h) = (input.width() as usize, input.height() as usize);
    let r = a.radius as usize;
    let mut out = Plane::new(region.width, region.height, dark);
    let out_width = (region.width as usize).max(1);
    try_for_each_band(out.as_mut_slice(), out_width, BAND_ROWS, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(out_width).enumerate() {
            let y = region.y as usize + first + i;
            let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
            let source = input.row(y as u32);
            for (j, out) in row.iter_mut().enumerate() {
                let x = region.x as usize + j;
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let n = ((x1 - x0) * (y1 - y0)) as f64;
                let sum = integral.area(&integral.sum, x0, y0, x1, y1) as f64;
                let value = f64::from(code(source[x]));
                let is_light = match a.local {
                    Local::Mean { offset } => value * n >= sum - f64::from(offset) * 65535.0 * n,
                    Local::Bradley { t } => value * n >= sum * (1.0 - f64::from(t)),
                    Local::Sauvola { k, range } => {
                        let squares = integral.area(&integral.squares, x0, y0, x1, y1) as f64;
                        let mean = sum / n;
                        let deviation = (squares / n - mean * mean).max(0.0).sqrt();
                        let range = f64::from(range) * 65535.0;
                        value >= mean * (1.0 + f64::from(k) * (deviation / range - 1.0))
                    }
                };
                *out = if is_light { light } else { dark };
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// Bins of Otsu's histogram.
const BINS: usize = 256;

/// Otsu's thresholds (1979) for splitting `input`'s tones into `classes` classes: the cuts that
/// make the variance between classes largest, found exactly by dynamic programming over a
/// 256-bin histogram (the multilevel form of Liao, Chen & Chung, 2001). Thresholds are tones,
/// ascending; a tone at or above the `k`-th threshold belongs to class `k + 1` or higher.
pub fn otsu(input: &Plane<f32>, classes: usize) -> Vec<f32> {
    let classes = classes.clamp(1, BINS);
    let mut histogram = [0u64; BINS];
    for &v in input.as_slice() {
        histogram[usize::from(code(v) >> 8)] += 1;
    }
    // Prefix sums of counts and of counts × bin, for the mean of any run of bins.
    let mut count = [0f64; BINS + 1];
    let mut moment = [0f64; BINS + 1];
    for (i, &h) in histogram.iter().enumerate() {
        count[i + 1] = count[i] + h as f64;
        moment[i + 1] = moment[i] + h as f64 * i as f64;
    }
    // The class from bin `a` up to bin `b` (exclusive) adds w·μ² = M² / W to the between-class sum.
    let score = |a: usize, b: usize| {
        let w = count[b] - count[a];
        if w > 0.0 {
            let m = moment[b] - moment[a];
            m * m / w
        } else {
            0.0
        }
    };
    // best[k][b]: the highest score for bins 0..b in k + 1 classes; cut[k][b] where the last starts.
    let mut best = vec![[f64::NEG_INFINITY; BINS + 1]; classes];
    let mut cut = vec![[0usize; BINS + 1]; classes];
    for (b, best) in best[0].iter_mut().enumerate() {
        *best = score(0, b);
    }
    for k in 1..classes {
        for b in k..=BINS {
            for a in k..=b {
                let s = best[k - 1][a] + score(a, b);
                // Strictly better only, so ties keep the lowest cut and the result is unique.
                if s > best[k][b] {
                    best[k][b] = s;
                    cut[k][b] = a;
                }
            }
        }
    }
    let mut cuts = vec![0usize; classes - 1];
    let mut b = BINS;
    for k in (1..classes).rev() {
        b = cut[k][b];
        cuts[k - 1] = b;
    }
    cuts.into_iter().map(|bin| bin as f32 / BINS as f32).collect()
}

/// Sorts each pixel into a class by `thresholds` (ascending tones, as [`otsu`] gives) and takes
/// the level of `ramp` with the class's number, the darkest for class 0.
pub fn classify(
    input: &Plane<f32>,
    thresholds: &[f32],
    ramp: &ToneRamp,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let levels: Vec<u8> = (0..ramp.len()).map(|l| ramp.palette_index(l)).collect();
    classify_levels(input, thresholds, &levels, cancel)
}

/// [`classify`] to palette indices by level.
pub(crate) fn classify_levels(
    input: &Plane<f32>,
    thresholds: &[f32],
    levels: &[u8],
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let last = levels.len() - 1;
    // Compared as bins, as the histogram saw them.
    let bins: Vec<u16> = thresholds.iter().map(|&t| (t * BINS as f32).round() as u16).collect();
    let width = (input.width() as usize).max(1);
    let mut out = Plane::new(input.width(), input.height(), 0u8);
    try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(width).enumerate() {
            for (out, &v) in row.iter_mut().zip(input.row((first + i) as u32)) {
                let bin = code(v) >> 8;
                let class = bins.iter().filter(|&&t| bin >= t).count();
                *out = levels[class.min(last)];
            }
        }
        Ok(())
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_color::{Palette, Space};

    #[test]
    fn otsu_splits_two_humps() {
        let input = Plane::from_fn(100, 10, |x, _| if x < 60 { 0.2 } else { 0.8 });
        let t = otsu(&input, 2);
        assert_eq!(t.len(), 1);
        assert!(t[0] > 0.2 && t[0] <= 0.8, "{t:?}");
        let three = Plane::from_fn(90, 1, |x, _| [0.1, 0.5, 0.9][x as usize / 30]);
        let t = otsu(&three, 3);
        assert!(t[0] > 0.1 && t[0] <= 0.5 && t[1] > 0.5 && t[1] <= 0.9, "{t:?}");
        let ramp = ToneRamp::new(&Palette::gray(3), Space::Linear);
        let out = classify(&three, &t, &ramp, &CancelToken::never()).unwrap();
        let levels: Vec<u8> = [0, 45, 89].iter().map(|&x| out.get(x, 0)).collect();
        assert_eq!(levels, [0, 1, 2]);
    }

    #[test]
    fn otsu_matches_a_brute_force_search() {
        let input = Plane::from_fn(64, 64, |x, y| ((x * 7 + y * 3) % 50) as f32 / 49.0 * 0.6 + 0.2);
        let t = otsu(&input, 2)[0];
        // The classic single-threshold Otsu, by trying every bin.
        let codes: Vec<usize> = input.as_slice().iter().map(|&v| usize::from(code(v) >> 8)).collect();
        let mut best = (0usize, f64::NEG_INFINITY);
        for cut in 1..256 {
            let (lo, hi): (Vec<f64>, Vec<f64>) = (
                codes.iter().filter(|&&c| c < cut).map(|&c| c as f64).collect(),
                codes.iter().filter(|&&c| c >= cut).map(|&c| c as f64).collect(),
            );
            if lo.is_empty() || hi.is_empty() {
                continue;
            }
            let (m0, m1) = (
                lo.iter().sum::<f64>() / lo.len() as f64,
                hi.iter().sum::<f64>() / hi.len() as f64,
            );
            let between = lo.len() as f64 * hi.len() as f64 * (m0 - m1) * (m0 - m1);
            if between > best.1 + 1e-9 {
                best = (cut, between);
            }
        }
        assert_eq!((t * 256.0).round() as usize, best.0);
    }

    #[test]
    fn adaptive_finds_text_under_uneven_light() {
        // Dark strokes on a background that brightens from left to right.
        let input = Plane::from_fn(120, 40, |x, y| {
            let light = 0.3 + 0.6 * x as f32 / 119.0;
            if x % 15 < 2 && (5..35).contains(&y) {
                light * 0.4
            } else {
                light
            }
        });
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        for local in [
            Local::Mean { offset: 0.03 },
            Local::Sauvola { k: 0.2, range: 0.5 },
            Local::Bradley { t: 0.15 },
        ] {
            let a = Adaptive { local, radius: 7 };
            let out = adaptive_threshold(&input, &ramp, &a, input.rect(), &CancelToken::never()).unwrap();
            for x in [1u32, 61, 106] {
                assert_eq!(out.get(x, 20), 0, "{local:?} stroke at {x}");
                assert_eq!(out.get(x + 6, 20), 1, "{local:?} background at {x}");
            }
        }
    }

    #[test]
    fn a_tile_with_its_halo_matches_the_whole() {
        let input = Plane::from_fn(70, 50, |x, y| ((x * 13 + y * 7) % 23) as f32 / 22.0);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
        let a = Adaptive {
            local: Local::Sauvola { k: 0.3, range: 0.5 },
            radius: 5,
        };
        let whole = adaptive_threshold(&input, &ramp, &a, input.rect(), &CancelToken::never()).unwrap();
        let tile = Rect::new(20, 10, 30, 25);
        let halo = Rect::new(15, 5, 40, 35);
        let part = adaptive_threshold(
            &input.crop(halo),
            &ramp,
            &a,
            Rect::new(5, 5, 30, 25),
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(part, whole.crop(tile));
    }
}
