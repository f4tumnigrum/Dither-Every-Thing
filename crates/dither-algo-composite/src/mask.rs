//! Gradients, combining and reshaping masks, and dithering them to one bit.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Plane};

use crate::{BAND, Error, blur, same_size, smoothstep};

/// What a gradient does past its ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Extend {
    /// Holds the end values.
    #[default]
    Pad,
    /// Starts again.
    Repeat,
    /// Runs back and forth.
    Reflect,
}

impl Extend {
    fn apply(self, t: f32) -> f32 {
        match self {
            Self::Pad => t.clamp(0.0, 1.0),
            Self::Repeat => t - t.floor(),
            Self::Reflect => {
                let m = t.rem_euclid(2.0);
                if m > 1.0 { 2.0 - m } else { m }
            }
        }
    }
}

/// A gradient mask, in output pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gradient {
    /// 0 at `from`, 1 at `to`, constant across the line between them.
    Linear { from: [f32; 2], to: [f32; 2] },
    /// 0 at `center`, 1 at `radius` (an ellipse when the two radii differ, turned by `angle`).
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        angle: f32,
    },
}

/// A `width × height` gradient mask. `smooth` eases it with a smoothstep instead of a straight
/// ramp; `extend` says what happens past the ends.
pub fn gradient(
    shape: &Gradient,
    extend: Extend,
    smooth: bool,
    width: u32,
    height: u32,
    cancel: &CancelToken,
) -> Result<Plane<f32>, Error> {
    let at = |x: f32, y: f32| -> f32 {
        match *shape {
            Gradient::Linear { from, to } => {
                let d = [to[0] - from[0], to[1] - from[1]];
                let length2 = d[0] * d[0] + d[1] * d[1];
                if length2 <= 0.0 {
                    return 0.0;
                }
                ((x - from[0]) * d[0] + (y - from[1]) * d[1]) / length2
            }
            Gradient::Radial { center, radius, angle } => {
                let (s, c) = libm::sincosf(angle);
                let (dx, dy) = (x - center[0], y - center[1]);
                let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                let (rx, ry) = (radius[0].abs().max(1e-6), radius[1].abs().max(1e-6));
                ((u / rx) * (u / rx) + (v / ry) * (v / ry)).sqrt()
            }
        }
    };
    let mut out = Plane::new(width, height, 0.0f32);
    let w = width as usize;
    try_for_each_band(out.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(w).enumerate() {
            let y = (first + i) as f32 + 0.5;
            for (x, o) in row.iter_mut().enumerate() {
                let t = extend.apply(at(x as f32 + 0.5, y));
                *o = if smooth { smoothstep(0.0, 1.0, t) } else { t };
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

/// How two masks make one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Combine {
    /// The union: `a + b − ab`, which adds coverage without going past 1 and treats
    /// antialiased edges as independent coverage.
    #[default]
    Add,
    /// `a` with `b` taken out: `a(1 − b)`.
    Subtract,
    /// Where both are: `ab`.
    Intersect,
    /// Where one or the other but not both: `a + b − 2ab`.
    Difference,
    /// The larger of the two.
    Max,
    /// The smaller of the two.
    Min,
}

impl Combine {
    pub const ALL: [Combine; 6] = [
        Self::Add,
        Self::Subtract,
        Self::Intersect,
        Self::Difference,
        Self::Max,
        Self::Min,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
            Self::Difference => "difference",
            Self::Max => "max",
            Self::Min => "min",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    #[inline]
    pub fn apply(self, a: f32, b: f32) -> f32 {
        let (a, b) = (a.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
        match self {
            Self::Add => a + b - a * b,
            Self::Subtract => a * (1.0 - b),
            Self::Intersect => a * b,
            Self::Difference => a + b - 2.0 * a * b,
            Self::Max => a.max(b),
            Self::Min => a.min(b),
        }
    }
}

/// `a` and `b` combined pixel by pixel.
pub fn combine(a: &Plane<f32>, b: &Plane<f32>, how: Combine) -> Result<Plane<f32>, Error> {
    same_size((a.width(), a.height()), (b.width(), b.height()))?;
    let data = a
        .as_slice()
        .iter()
        .zip(b.as_slice())
        .map(|(&a, &b)| how.apply(a, b))
        .collect();
    Ok(Plane::from_vec(a.width(), a.height(), data).expect("same size"))
}

/// `1 − m`.
pub fn invert(mask: &Plane<f32>) -> Plane<f32> {
    mask.map(|v| 1.0 - v.clamp(0.0, 1.0))
}

/// Grows (`grow > 0`) or shrinks the mask by about `grow` pixels, then softens its edge with a
/// Gaussian of standard deviation `radius / 2`.
///
/// Growing blurs the mask and moves the half-way level, which for a straight edge moves the edge
/// by the same distance; it is exact for edges straighter than the blur and close for corners.
pub fn feather(mask: &Plane<f32>, radius: f32, grow: f32, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let mut out = mask.map(|v| v.clamp(0.0, 1.0));
    if grow != 0.0 {
        // Blur so the edge ramp is linear-ish over ±2σ, then threshold at the level the shifted
        // edge has: for a step blurred by σ, the level at distance d is Φ(d/σ).
        let sigma = (grow.abs() / 1.5).max(0.5);
        let blurred = blur::gaussian(&out, sigma, cancel)?;
        let level = 1.0 - normal_cdf(grow / sigma);
        // A narrow smoothstep around the level keeps the new edge antialiased.
        let soft = 0.5 * (normal_cdf(grow / sigma + 0.5 / sigma) - normal_cdf(grow / sigma - 0.5 / sigma));
        out = blurred.map(|v| smoothstep(level - soft, level + soft, v));
    }
    if radius > 0.0 {
        out = blur::gaussian(&out, radius / 2.0, cancel)?;
    }
    Ok(out)
}

/// The standard normal distribution function, from `libm::erff`.
fn normal_cdf(x: f32) -> f32 {
    0.5 * (1.0 + libm::erff(x / std::f32::consts::SQRT_2))
}

/// 1 where the mask reaches `level`, else 0; with `softness` above 0, a smoothstep from
/// `level − softness` to `level + softness` instead.
pub fn threshold(mask: &Plane<f32>, level: f32, softness: f32) -> Plane<f32> {
    let soft = softness.max(0.0);
    mask.map(|v| smoothstep(level - soft, level + soft, v))
}

/// How a mask becomes one bit per pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskDither {
    /// On where the mask reaches `level`, a 16-bit fixed-point value.
    Threshold(u16),
    /// Ordered by a Bayer matrix of side `2^order` (Bayer, 1973), so a half-covered region selects
    /// half its pixels in an even pattern.
    Bayer(u8),
}

/// The Bayer matrix of side `2^order`, as 16-bit thresholds with the same spacing as a
/// matrix of `n²` levels: entry `i` becomes `(i + 0.5) / n² · 65536`.
pub fn bayer(order: u8) -> Plane<u16> {
    let order = order.clamp(1, 8);
    let n = 1u32 << order;
    let levels = u64::from(n * n);
    Plane::from_fn(n, n, |x, y| {
        let mut index = 0u32;
        let (mut x, mut y) = (x, y);
        for _ in 0..order {
            index = (index << 2) | (((x ^ y) & 1) << 1) | (y & 1);
            x >>= 1;
            y >>= 1;
        }
        // The first (lowest) coordinate bits already occupy the highest rank digit.
        ((u64::from(index) * 2 + 1) * 65536 / (2 * levels)) as u16
    })
}

/// The mask quantized to 0 or 1 at each pixel. The pattern is indexed by absolute coordinates
/// offset by `origin`, so tiles agree with the whole.
pub fn dither_mask(mask: &Plane<f32>, how: MaskDither, origin: [u32; 2]) -> Plane<u8> {
    let to_u16 = |v: f32| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
    match how {
        MaskDither::Threshold(level) => mask.map(|v| u8::from(to_u16(v) >= level.max(1))),
        MaskDither::Bayer(order) => {
            let matrix = bayer(order);
            let n = matrix.width();
            Plane::from_fn(mask.width(), mask.height(), |x, y| {
                // At least 1, so an empty mask selects nothing whatever the matrix size.
                let t = matrix.get((x + origin[0]) % n, (y + origin[1]) % n).max(1);
                u8::from(to_u16(mask.get(x, y)) >= t)
            })
        }
    }
}

/// The weights of source samples `0..from` under each of `to` equal output intervals: for output
/// `i`, the overlap of `[i·from/to, (i+1)·from/to)` with each source sample, summing to 1.
fn area_weights(from: u32, to: u32) -> Vec<Vec<(usize, f32)>> {
    let ratio = f64::from(from) / f64::from(to);
    (0..to)
        .map(|i| {
            let (start, end) = (f64::from(i) * ratio, f64::from(i + 1) * ratio);
            let mut taps = Vec::new();
            let mut s = start.floor() as usize;
            while (s as f64) < end && s < from as usize {
                let overlap = end.min(s as f64 + 1.0) - start.max(s as f64);
                if overlap > 0.0 {
                    taps.push((s, (overlap / ratio) as f32));
                }
                s += 1;
            }
            taps
        })
        .collect()
}

/// `mask` at `width × height` by area averaging: shrinking keeps the covered fraction of each
/// output pixel, as a mask for a dither at a larger pixel size should.
pub fn resample(mask: &Plane<f32>, width: u32, height: u32) -> Plane<f32> {
    if (mask.width(), mask.height()) == (width, height) || mask.is_empty() {
        return if mask.is_empty() {
            Plane::new(width, height, 0.0)
        } else {
            mask.clone()
        };
    }
    let across = area_weights(mask.width(), width);
    let down = area_weights(mask.height(), height);
    let rows: Vec<Vec<f32>> = mask
        .rows()
        .map(|row| {
            across
                .iter()
                .map(|taps| taps.iter().map(|&(s, w)| row[s] * w).sum())
                .collect()
        })
        .collect();
    Plane::from_fn(width, height, |x, y| {
        down[y as usize].iter().map(|&(s, w)| rows[s][x as usize] * w).sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_and_radial_gradients() {
        let never = CancelToken::never();
        let linear = Gradient::Linear {
            from: [0.0, 0.0],
            to: [10.0, 0.0],
        };
        let g = gradient(&linear, Extend::Pad, false, 12, 2, &never).unwrap();
        assert!((g.get(0, 0) - 0.05).abs() < 1e-6);
        assert!((g.get(4, 1) - 0.45).abs() < 1e-6);
        assert_eq!(g.get(11, 0), 1.0);
        let r = gradient(&linear, Extend::Repeat, false, 12, 1, &never).unwrap();
        assert!((r.get(10, 0) - 0.05).abs() < 1e-5);
        let f = gradient(&linear, Extend::Reflect, false, 12, 1, &never).unwrap();
        assert!((f.get(10, 0) - 0.95).abs() < 1e-5);
        let radial = Gradient::Radial {
            center: [4.5, 4.5],
            radius: [4.0, 4.0],
            angle: 0.0,
        };
        let g = gradient(&radial, Extend::Pad, true, 10, 10, &never).unwrap();
        assert_eq!(g.get(4, 4), 0.0);
        // A pixel centre one pixel out is a quarter of the way: smoothstep(0.25).
        assert!((g.get(5, 4) - 0.156_25).abs() < 1e-6);
        assert_eq!(g.get(0, 0), 1.0);
    }

    #[test]
    fn combine_and_invert() {
        let a = Plane::from_vec(4, 1, vec![0.0, 1.0, 0.5, 1.0]).unwrap();
        let b = Plane::from_vec(4, 1, vec![0.0, 0.0, 0.5, 1.0]).unwrap();
        let get = |how| combine(&a, &b, how).unwrap().into_vec();
        assert_eq!(get(Combine::Add), [0.0, 1.0, 0.75, 1.0]);
        assert_eq!(get(Combine::Subtract), [0.0, 1.0, 0.25, 0.0]);
        assert_eq!(get(Combine::Intersect), [0.0, 0.0, 0.25, 1.0]);
        assert_eq!(get(Combine::Difference), [0.0, 1.0, 0.5, 0.0]);
        assert_eq!(get(Combine::Max), [0.0, 1.0, 0.5, 1.0]);
        assert_eq!(get(Combine::Min), [0.0, 0.0, 0.5, 1.0]);
        assert_eq!(invert(&a).into_vec(), [1.0, 0.0, 0.5, 0.0]);
        assert!(combine(&a, &Plane::new(3, 1, 0.0), Combine::Add).is_err());
        for c in Combine::ALL {
            assert_eq!(Combine::from_name(c.name()), Some(c));
        }
    }

    #[test]
    fn feather_grows_and_shrinks_edges() {
        let never = CancelToken::never();
        // A half plane with its edge at x = 32.
        let half = Plane::from_fn(64, 8, |x, _| f32::from(u8::from(x < 32)));
        let area = |m: &Plane<f32>| m.row(4).iter().sum::<f32>();
        let grown = feather(&half, 0.0, 4.0, &never).unwrap();
        assert!((area(&grown) - 36.0).abs() < 0.6, "{}", area(&grown));
        let shrunk = feather(&half, 0.0, -4.0, &never).unwrap();
        assert!((area(&shrunk) - 28.0).abs() < 0.6, "{}", area(&shrunk));
        let soft = feather(&half, 6.0, 0.0, &never).unwrap();
        assert!((area(&soft) - 32.0).abs() < 0.01);
        assert!(soft.get(31, 4) < 1.0 && soft.get(31, 4) > 0.5);
    }

    #[test]
    fn resampling_keeps_coverage() {
        let half = Plane::from_fn(9, 6, |x, _| f32::from(u8::from(x < 4)));
        let small = resample(&half, 3, 2);
        assert!((small.get(0, 0) - 1.0).abs() < 1e-6);
        assert!((small.get(1, 0) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(small.get(2, 1), 0.0);
        let total = |m: &Plane<f32>| m.as_slice().iter().sum::<f32>() / m.len() as f32;
        assert!((total(&small) - total(&half)).abs() < 1e-6);
        let big = resample(&half, 18, 12);
        assert!((total(&big) - total(&half)).abs() < 1e-6);
    }

    #[test]
    fn thresholds_and_bayer() {
        let m = Plane::from_vec(3, 1, vec![0.2, 0.5, 0.8]).unwrap();
        assert_eq!(threshold(&m, 0.5, 0.0).into_vec(), [0.0, 1.0, 1.0]);
        let b = bayer(1);
        // The classic 2×2 matrix [[0, 2], [3, 1]] / 4.
        let ranks: Vec<u16> = b.as_slice().iter().map(|&t| t / 16384).collect();
        assert_eq!(ranks, [0, 2, 3, 1]);
        let b4 = bayer(2);
        let ranks: Vec<u16> = b4.as_slice().iter().map(|&t| t / 4096).collect();
        assert_eq!(ranks, [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5]);
        for order in 1..=4 {
            let n = 1 << order;
            let mask = Plane::new(n, n, 0.5);
            assert_eq!(
                dither_mask(&mask, MaskDither::Bayer(order as u8), [0, 0]),
                Plane::from_fn(n, n, |x, y| u8::from((x + y) % 2 == 0)),
            );
        }
        let b8 = bayer(3);
        let mut seen: Vec<u16> = b8.as_slice().to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 64);
        // A flat half mask turns on half the pixels of every matrix tile.
        let half = Plane::new(16, 16, 0.5);
        let bits = dither_mask(&half, MaskDither::Bayer(2), [0, 0]);
        assert_eq!(bits.as_slice().iter().map(|&b| u32::from(b)).sum::<u32>(), 128);
        let none = dither_mask(&Plane::new(4, 4, 0.0), MaskDither::Bayer(2), [0, 0]);
        assert!(none.as_slice().iter().all(|&b| b == 0));
        let all = dither_mask(&Plane::new(4, 4, 1.0), MaskDither::Bayer(2), [0, 0]);
        assert!(all.as_slice().iter().all(|&b| b == 1));
        let t = dither_mask(&m, MaskDither::Threshold(32768), [0, 0]);
        assert_eq!(t.into_vec(), [0, 1, 1]);
    }
}
