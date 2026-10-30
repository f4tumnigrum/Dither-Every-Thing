//! Resampling with a choice of filter, separable in x then y, and the pixel-art upscalers.

use dither_base::Plane;
use dither_base::par::BAND_ROWS;

use crate::resize::resize;
use crate::util::{bands, clamp};

/// The reconstruction filter of [`resample`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// The source pixel under each output pixel's centre; keeps hard pixels.
    Nearest,
    /// A triangle: linear interpolation, widened to average when shrinking.
    Bilinear,
    /// The Catmull–Rom cubic (B = 0, C = 1/2): sharp, slight ringing.
    CatmullRom,
    /// The Mitchell–Netravali cubic (Mitchell and Netravali 1988, B = C = 1/3): balanced blur and ringing.
    Mitchell,
    /// Lanczos with three lobes (Duchon 1979): the sharpest, rings most.
    Lanczos3,
    /// Area averaging when shrinking and linear when growing: [`resize`], the default before dithering.
    #[default]
    Area,
}

impl Filter {
    /// How far the kernel reaches, in source pixels at scale 1.
    fn support(self) -> f64 {
        match self {
            Self::Nearest | Self::Area => 0.5,
            Self::Bilinear => 1.0,
            Self::CatmullRom | Self::Mitchell => 2.0,
            Self::Lanczos3 => 3.0,
        }
    }

    fn weight(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Self::Nearest | Self::Area => f64::from(u8::from(x < 0.5)),
            Self::Bilinear => (1.0 - x).max(0.0),
            Self::CatmullRom => cubic(x, 0.0, 0.5),
            Self::Mitchell => cubic(x, 1.0 / 3.0, 1.0 / 3.0),
            Self::Lanczos3 => {
                if x < 1e-12 {
                    1.0
                } else if x < 3.0 {
                    let px = std::f64::consts::PI * x;
                    3.0 * libm::sin(px) * libm::sin(px / 3.0) / (px * px)
                } else {
                    0.0
                }
            }
        }
    }
}

/// The Mitchell–Netravali family of cubics at `x ≥ 0`.
fn cubic(x: f64, b: f64, c: f64) -> f64 {
    if x < 1.0 {
        ((12.0 - 9.0 * b - 6.0 * c) * x * x * x + (-18.0 + 12.0 * b + 6.0 * c) * x * x + (6.0 - 2.0 * b)) / 6.0
    } else if x < 2.0 {
        ((-b - 6.0 * c) * x * x * x + (6.0 * b + 30.0 * c) * x * x + (-12.0 * b - 48.0 * c) * x + (8.0 * b + 24.0 * c))
            / 6.0
    } else {
        0.0
    }
}

/// Source samples and weights for each output sample along one axis: output `i` is the sum of
/// `weights[i][k] × source[start[i] + k]`.
struct Weights {
    start: Vec<usize>,
    weights: Vec<Vec<f32>>,
}

/// Weights from `from` samples to `to`, the kernel widened by the shrink factor so shrinking
/// filters out what the smaller size cannot hold. Taps past the ends fold onto the border sample,
/// which is how edges repeat; each output's weights sum to 1.
fn weights(filter: Filter, from: usize, to: usize) -> Weights {
    let scale = from as f64 / to as f64;
    let widen = scale.max(1.0);
    let support = filter.support() * widen;
    let mut start = Vec::with_capacity(to);
    let mut all = Vec::with_capacity(to);
    for i in 0..to {
        let centre = (i as f64 + 0.5) * scale;
        let lo = (centre - support).floor() as isize;
        let hi = (centre + support).ceil() as isize;
        let first = clamp(lo, from);
        let last = clamp(hi, from);
        let mut w = vec![0.0f64; last - first + 1];
        for j in lo..=hi {
            let k = filter.weight((j as f64 + 0.5 - centre) / widen);
            w[clamp(j, from) - first] += k;
        }
        let total: f64 = w.iter().sum();
        start.push(first);
        all.push(w.iter().map(|v| (v / total) as f32).collect());
    }
    Weights { start, weights: all }
}

/// Resamples `input` to `width × height` through `filter`, each axis on its own. Edges repeat the
/// border samples. [`Filter::Area`] gives exactly what [`resize`] gives.
///
/// # Panics
/// If either size is 0.
pub fn resample(input: &Plane<f32>, width: u32, height: u32, filter: Filter) -> Plane<f32> {
    assert!(width > 0 && height > 0, "resample to {width}×{height}");
    if filter == Filter::Area {
        return resize(input, width, height);
    }
    if (width, height) == (input.width(), input.height()) || input.is_empty() {
        return input.clone();
    }
    if filter == Filter::Nearest {
        let pick = |from: u32, to: u32| -> Vec<usize> {
            let scale = f64::from(from) / f64::from(to);
            (0..to)
                .map(|i| (((f64::from(i) + 0.5) * scale) as usize).min(from as usize - 1))
                .collect()
        };
        let (columns, rows) = (pick(input.width(), width), pick(input.height(), height));
        let w = width as usize;
        return bands(width, height, BAND_ROWS, |first, band| {
            for (i, out) in band.chunks_mut(w).enumerate() {
                let source = input.row(rows[first + i] as u32);
                for (o, &x) in out.iter_mut().zip(&columns) {
                    *o = source[x];
                }
            }
        });
    }
    let across = weights(filter, input.width() as usize, width as usize);
    let w = width as usize;
    let wide = bands(width, input.height(), BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(w).enumerate() {
            let src = input.row((first + i) as u32);
            for (x, out) in row.iter_mut().enumerate() {
                let taps = &across.weights[x];
                *out = src[across.start[x]..][..taps.len()]
                    .iter()
                    .zip(taps)
                    .map(|(v, w)| v * w)
                    .sum();
            }
        }
    });
    let down = weights(filter, input.height() as usize, height as usize);
    bands(width, height, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(w).enumerate() {
            let y = first + i;
            for (k, &weight) in down.weights[y].iter().enumerate() {
                let src = wide.row((down.start[y] + k) as u32);
                for (out, v) in row.iter_mut().zip(src) {
                    *out += v * weight;
                }
            }
        }
    })
}

/// Whether two pixels of `planes` match in every channel within `tolerance`.
#[inline]
fn same(planes: &[&Plane<f32>], a: (u32, u32), b: (u32, u32), tolerance: f32) -> bool {
    planes
        .iter()
        .all(|p| (p.get(a.0, a.1) - p.get(b.0, b.1)).abs() <= tolerance)
}

/// Enlarges pixel art by `factor` (2 or 3), choosing for each new pixel one of the source pixels
/// around it by the `rule` given the source position, so no new colors appear.
fn upscale(
    planes: &[&Plane<f32>],
    factor: u32,
    rule: impl Fn(&dyn Fn(i32, i32) -> (u32, u32), &dyn Fn((u32, u32), (u32, u32)) -> bool, u32, u32) -> (u32, u32)
    + Sync
    + Send,
    tolerance: f32,
) -> Vec<Plane<f32>> {
    let (width, height) = crate::util::same_size(planes);
    if planes[0].is_empty() {
        return crate::util::cloned(planes);
    }
    let (ow, oh) = (width * factor, height * factor);
    let (ch, w) = (planes.len(), ow as usize);
    let rows = BAND_ROWS * factor as usize;
    let stacked =
        crate::util::try_bands_stacked(ch, ow, oh, rows, &dither_base::CancelToken::never(), |first, band| {
            for (i, out) in band.chunks_mut(ch * w).enumerate() {
                let oy = (first + i) as u32;
                let (y, sy) = (oy / factor, oy % factor);
                for ox in 0..ow {
                    let (x, sx) = (ox / factor, ox % factor);
                    let at = |dx: i32, dy: i32| {
                        (
                            clamp(x as isize + dx as isize, width as usize) as u32,
                            clamp(y as isize + dy as isize, height as usize) as u32,
                        )
                    };
                    let eq = |a: (u32, u32), b: (u32, u32)| same(planes, a, b, tolerance);
                    let (px, py) = rule(&at, &eq, sx, sy);
                    for (c, plane) in planes.iter().enumerate() {
                        out[c * w + ox as usize] = plane.get(px, py);
                    }
                }
            }
        });
    stacked.expect("never cancelled")
}

/// Scale2x (Mazzoleni 2001), the same rules as EPX (Johnston, LucasArts, 1992): doubles pixel art
/// and rounds its diagonals, copying source pixels only. Pixels match when every channel is within
/// `tolerance`; 0 asks for exact matches, as the algorithm intends.
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn scale2x(planes: &[&Plane<f32>], tolerance: f32) -> Vec<Plane<f32>> {
    upscale(
        planes,
        2,
        |at, eq, sx, sy| {
            let (e, b, d, f, h) = (at(0, 0), at(0, -1), at(-1, 0), at(1, 0), at(0, 1));
            if eq(b, h) || eq(d, f) {
                return e;
            }
            match (sx, sy) {
                (0, 0) if eq(d, b) => d,
                (1, 0) if eq(b, f) => f,
                (0, 1) if eq(d, h) => d,
                (1, 1) if eq(h, f) => f,
                _ => e,
            }
        },
        tolerance,
    )
}

/// Scale3x (Mazzoleni 2001): triples pixel art, the three-times counterpart of [`scale2x`].
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn scale3x(planes: &[&Plane<f32>], tolerance: f32) -> Vec<Plane<f32>> {
    upscale(
        planes,
        3,
        |at, eq, sx, sy| {
            let (a, b, c) = (at(-1, -1), at(0, -1), at(1, -1));
            let (d, e, f) = (at(-1, 0), at(0, 0), at(1, 0));
            let (g, h, i) = (at(-1, 1), at(0, 1), at(1, 1));
            if eq(b, h) || eq(d, f) {
                return e;
            }
            let pick = match (sx, sy) {
                (0, 0) => eq(d, b).then_some(d),
                (1, 0) => ((eq(d, b) && !eq(e, c)) || (eq(b, f) && !eq(e, a))).then_some(b),
                (2, 0) => eq(b, f).then_some(f),
                (0, 1) => ((eq(d, b) && !eq(e, g)) || (eq(d, h) && !eq(e, a))).then_some(d),
                (2, 1) => ((eq(b, f) && !eq(e, i)) || (eq(h, f) && !eq(e, c))).then_some(f),
                (0, 2) => eq(d, h).then_some(d),
                (1, 2) => ((eq(d, h) && !eq(e, i)) || (eq(h, f) && !eq(e, g))).then_some(h),
                (2, 2) => eq(h, f).then_some(f),
                _ => None,
            };
            pick.unwrap_or(e)
        },
        tolerance,
    )
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "these tests check exact values")]
mod tests {
    use super::*;
    use crate::util::testing::{in_pool, max_difference, picture};

    const FILTERS: [Filter; 6] = [
        Filter::Nearest,
        Filter::Bilinear,
        Filter::CatmullRom,
        Filter::Mitchell,
        Filter::Lanczos3,
        Filter::Area,
    ];

    #[test]
    fn kernels_sum_to_one_and_flat_stays_flat() {
        for filter in FILTERS {
            for (from, to) in [(10, 3), (7, 19), (100, 99), (1, 5)] {
                for w in weights(filter, from, to).weights {
                    assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{filter:?} {from}→{to}");
                }
            }
            let flat = Plane::new(9, 6, 0.3f32);
            for (w, h) in [(4, 3), (20, 13), (9, 1)] {
                let out = resample(&flat, w, h, filter);
                assert!(max_difference(&out, &Plane::new(w, h, 0.3)) < 1e-6, "{filter:?}");
            }
        }
    }

    #[test]
    fn area_is_resize_and_cubics_interpolate() {
        let input = picture(31, 17, 2);
        assert_eq!(resample(&input, 12, 40, Filter::Area), resize(&input, 12, 40));
        // Interpolating kernels go through the samples when the scale is a whole number.
        for filter in [Filter::Bilinear, Filter::CatmullRom, Filter::Lanczos3] {
            let k = weights(filter, 4, 4);
            assert!(
                k.weights
                    .iter()
                    .all(|w| w.iter().filter(|&&v| v.abs() > 1e-6).count() == 1)
            );
        }
        assert!((cubic(0.0, 1.0 / 3.0, 1.0 / 3.0) - 8.0 / 9.0).abs() < 1e-12);
        let ramp = Plane::from_fn(16, 1, |x, _| x as f32);
        let up = resample(&ramp, 32, 1, Filter::CatmullRom);
        // Output 9 is centred at source 4.75, between samples 4 and 5: on a ramp, that value.
        assert!((up.get(9, 0) - 4.25).abs() < 1e-4, "{}", up.get(9, 0));
    }

    #[test]
    fn nearest_repeats_pixels() {
        let input = Plane::from_fn(3, 2, |x, y| (y * 3 + x) as f32);
        let big = resample(&input, 6, 4, Filter::Nearest);
        assert_eq!(big.row(0), &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0]);
        assert_eq!(big.row(3), &[3.0, 3.0, 4.0, 4.0, 5.0, 5.0]);
    }

    #[test]
    fn scale2x_on_a_known_pattern() {
        let input = Plane::from_vec(3, 3, vec![0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]).unwrap();
        let out = scale2x(&[&input], 0.0);
        #[rustfmt::skip]
        let expected = [
            0.0, 0.0, 1.0, 1.0, 0.0, 0.0,
            0.0, 1.0, 1.0, 1.0, 0.0, 0.0,
            1.0, 1.0, 1.0, 0.0, 0.0, 0.0,
            1.0, 1.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        assert_eq!(out[0].as_slice(), &expected);
    }

    #[test]
    fn scale3x_keeps_flat_areas_and_copies_colors() {
        let input = picture(9, 8, 4).map(|v| (v * 4.0).round() / 4.0);
        let out = scale3x(&[&input, &input], 0.0);
        assert_eq!((out[0].width(), out[0].height()), (27, 24));
        let colors: std::collections::BTreeSet<u32> = input.as_slice().iter().map(|v| v.to_bits()).collect();
        assert!(out[0].as_slice().iter().all(|v| colors.contains(&v.to_bits())));
        let flat = Plane::new(4, 4, 0.5f32);
        assert_eq!(scale3x(&[&flat], 0.0)[0], Plane::new(12, 12, 0.5));
        // The centre of each block is always the source pixel.
        assert!((0..8).all(|y| (0..9).all(|x| out[1].get(3 * x + 1, 3 * y + 1) == input.get(x, y))));
    }

    #[test]
    fn resampling_does_not_depend_on_the_thread_count() {
        let input = picture(70, 45, 8);
        let run = || {
            (
                resample(&input, 33, 90, Filter::Lanczos3),
                resample(&input, 140, 20, Filter::Mitchell),
                scale2x(&[&input], 0.01),
            )
        };
        assert_eq!(in_pool(1, run), in_pool(4, run));
    }
}
