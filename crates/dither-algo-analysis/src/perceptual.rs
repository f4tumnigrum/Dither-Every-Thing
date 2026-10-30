//! Perceptual error: the standard way halftones are judged (Pappas and Neuhoff, 1992; Analoui and
//! Allebach, 1992). The eye cannot see the dots, only their local average, so both images go
//! through a model of the eye's contrast sensitivity before they are compared.
//!
//! The model is Näsänen's (1984) exponential contrast sensitivity function, as used in direct
//! binary search: `H(f) = exp(−f / (c ln L + d))` for `f` in cycles per degree, `L` the adapting
//! luminance in cd/m², `c = 0.525`, `d = 3.91`. Its gain does not matter here and is normalized
//! to 1 at DC, so the filter keeps mean tone. A Gaussian with the same half-amplitude frequency
//! is offered as a faster approximation.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Image, Plane};
use dither_color::luminance;
use dither_color::transfer::linear_to_srgb;

use crate::fft::{Fft, fft2};
use crate::{BAND, Error, rgb_row, same_size};

/// Which contrast sensitivity model filters the images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CsfModel {
    /// Näsänen's exponential model, applied in the frequency domain.
    #[default]
    Nasanen,
    /// A Gaussian blur with the half-amplitude frequency of Näsänen's model: `σ = 0.2704 P / f₀`
    /// pixels for `P` pixels per degree and `f₀ = c ln L + d`.
    Gaussian,
}

/// A contrast sensitivity model and the viewing conditions it is evaluated for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Csf {
    pub model: CsfModel,
    /// Image pixels per degree of visual angle: about 40 for a 96 dpi screen seen from 60 cm,
    /// 62 for a 300 dpi print at 30 cm. More pixels per degree hide more of the pattern.
    pub pixels_per_degree: f32,
    /// The adapting luminance in cd/m², which sets how far the eye resolves; Näsänen's
    /// experiments and most halftoning papers use 11.
    pub luminance: f32,
}

impl Default for Csf {
    fn default() -> Self {
        Self {
            model: CsfModel::Nasanen,
            pixels_per_degree: 40.0,
            luminance: 11.0,
        }
    }
}

impl Csf {
    /// The decay frequency `f₀ = c ln L + d`, cycles per degree.
    fn f0(&self) -> f64 {
        0.525 * libm::log(f64::from(self.luminance.max(0.01))) + 3.91
    }

    /// `t` in `H(u) = exp(−2π t |u|)` for `u` in cycles per pixel: the length scale of the
    /// point spread function `t / (2π (t² + r²)^{3/2})`, in pixels.
    fn length(&self) -> f64 {
        f64::from(self.pixels_per_degree.max(0.01)) / (2.0 * std::f64::consts::PI * self.f0())
    }

    /// The standard deviation of the Gaussian approximation, pixels.
    pub fn gaussian_sigma(&self) -> f32 {
        (0.270_35 * f64::from(self.pixels_per_degree.max(0.01)) / self.f0()) as f32
    }

    /// The radius past which Näsänen's point spread function is cut. Its weight beyond `r` is
    /// `t / √(t² + r²)`, so at `16 t` the kernel keeps about 94% of it before renormalizing; the
    /// tail is too flat to change rankings of halftones.
    fn radius(&self) -> usize {
        ((16.0 * self.length()).ceil() as usize).clamp(4, 128)
    }
}

/// Reflects `i` into `0..n`, mirroring at the edges without repeating the border sample twice
/// (`… 2 1 0 1 2 …`).
fn reflect(i: i64, n: usize) -> usize {
    if n == 1 {
        return 0;
    }
    let period = 2 * (n as i64 - 1);
    let m = i.rem_euclid(period);
    (if m >= n as i64 { period - m } else { m }) as usize
}

/// The discrete point spread function of Näsänen's model, cut at `radius` and summing to 1: the
/// inverse transform of `H` sampled on a grid fine enough that aliasing is below `f32` precision
/// at the cut.
fn nasanen_kernel(csf: &Csf, radius: usize) -> Vec<f64> {
    let n = (4 * radius + 4).next_power_of_two().max(32);
    let t = csf.length();
    let fft = Fft::new(n);
    let mut re = vec![0.0f64; n * n];
    let mut im = vec![0.0f64; n * n];
    let freq = |k: usize| {
        let k = if k > n / 2 { k as f64 - n as f64 } else { k as f64 };
        k / n as f64
    };
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (freq(x), freq(y));
            re[y * n + x] = libm::exp(-2.0 * std::f64::consts::PI * t * (u * u + v * v).sqrt());
        }
    }
    fft2(&fft, &fft, &mut re, &mut im, true);
    let side = 2 * radius + 1;
    let mut kernel = vec![0.0f64; side * side];
    for dy in 0..side {
        for dx in 0..side {
            let (ox, oy) = (dx as i64 - radius as i64, dy as i64 - radius as i64);
            if ox * ox + oy * oy > (radius * radius) as i64 {
                continue;
            }
            let (sx, sy) = (ox.rem_euclid(n as i64) as usize, oy.rem_euclid(n as i64) as usize);
            kernel[dy * side + dx] = re[sy * n + sx];
        }
    }
    let total: f64 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    kernel
}

/// Convolves `plane` with a `(2r + 1)²` kernel by FFT, tile by tile (overlap-save), edges
/// mirrored. Tiles follow fixed boundaries, so the bits do not depend on the thread count.
fn convolve(plane: &Plane<f32>, kernel: &[f64], radius: usize, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let (w, h) = (plane.width() as usize, plane.height() as usize);
    let n = (4 * radius).next_power_of_two().clamp(64, 512);
    let valid = n - 2 * radius;
    let fft = Fft::new(n);
    let side = 2 * radius + 1;
    // The kernel's spectrum, centred on the origin with wraparound.
    let (mut kr, mut ki) = (vec![0.0f64; n * n], vec![0.0f64; n * n]);
    for dy in 0..side {
        for dx in 0..side {
            let (ox, oy) = (dx as i64 - radius as i64, dy as i64 - radius as i64);
            let (sx, sy) = (ox.rem_euclid(n as i64) as usize, oy.rem_euclid(n as i64) as usize);
            kr[sy * n + sx] = kernel[dy * side + dx];
        }
    }
    fft2(&fft, &fft, &mut kr, &mut ki, false);
    let mut out = Plane::new(plane.width(), plane.height(), 0.0f32);
    try_for_each_band(out.as_mut_slice(), w, valid, |first, band| {
        let rows = band.len() / w;
        let (mut re, mut im) = (vec![0.0f64; n * n], vec![0.0f64; n * n]);
        for tx in (0..w).step_by(valid) {
            cancel.check()?;
            for y in 0..n {
                let sy = reflect(first as i64 + y as i64 - radius as i64, h);
                let source = plane.row(sy as u32);
                for x in 0..n {
                    let sx = reflect(tx as i64 + x as i64 - radius as i64, w);
                    re[y * n + x] = f64::from(source[sx]);
                    im[y * n + x] = 0.0;
                }
            }
            fft2(&fft, &fft, &mut re, &mut im, false);
            for i in 0..n * n {
                let (a, b) = (re[i], im[i]);
                re[i] = a * kr[i] - b * ki[i];
                im[i] = a * ki[i] + b * kr[i];
            }
            fft2(&fft, &fft, &mut re, &mut im, true);
            for y in 0..rows {
                let row = &mut band[y * w..(y + 1) * w];
                for x in 0..valid.min(w - tx) {
                    row[tx + x] = re[(y + radius) * n + x + radius] as f32;
                }
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

/// A separable Gaussian blur, edges mirrored.
fn gaussian(plane: &Plane<f32>, sigma: f32, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i64;
    let k: Vec<f32> = (-radius..=radius)
        .map(|i| libm::expf(-((i * i) as f32) / (2.0 * sigma * sigma)))
        .collect();
    let total: f32 = k.iter().sum();
    let k: Vec<f32> = k.into_iter().map(|v| v / total).collect();
    let (w, h) = (plane.width() as usize, plane.height() as usize);
    let mut across = Plane::new(plane.width(), plane.height(), 0.0f32);
    try_for_each_band(across.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, out) in band.chunks_mut(w).enumerate() {
            let row = plane.row((first + i) as u32);
            for (x, o) in out.iter_mut().enumerate() {
                *o = k
                    .iter()
                    .enumerate()
                    .map(|(j, &kw)| kw * row[reflect(x as i64 + j as i64 - radius, w)])
                    .sum();
            }
        }
        Ok::<(), Error>(())
    })?;
    let mut out = Plane::new(plane.width(), plane.height(), 0.0f32);
    try_for_each_band(out.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, out) in band.chunks_mut(w).enumerate() {
            let y = first + i;
            for (j, &kw) in k.iter().enumerate() {
                let source = across.row(reflect(y as i64 + j as i64 - radius, h) as u32);
                for (o, v) in out.iter_mut().zip(source) {
                    *o += kw * v;
                }
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

/// `plane` as the eye sees it under `csf`: low-pass filtered, with its mean kept.
pub fn csf_filter(plane: &Plane<f32>, csf: &Csf, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    if plane.is_empty() {
        return Ok(plane.clone());
    }
    match csf.model {
        CsfModel::Gaussian => gaussian(plane, csf.gaussian_sigma(), cancel),
        CsfModel::Nasanen => {
            let radius = csf.radius();
            convolve(plane, &nasanen_kernel(csf, radius), radius, cancel)
        }
    }
}

/// The relative luminance of `image`, linear light.
fn luminance_plane(image: &Image) -> Plane<f32> {
    Plane::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b] = rgb_row(image, y);
        let x = x as usize;
        luminance([r[x], g[x], b[x]])
    })
}

/// How far a result is from its original as the eye sees them.
#[derive(Debug, Clone, PartialEq)]
pub struct PerceptualError {
    /// The mean squared difference of the filtered luminances, linear light (or sRGB-encoded
    /// with `encoded`), `0..=1`.
    pub mse: f64,
    /// `10 log10(1 / mse)` in decibels; infinite for identical images.
    pub psnr: f64,
    /// The squared filtered difference at each pixel.
    pub heat: Plane<f32>,
    /// Mean luminance of the original and of the result, linear light.
    pub mean: (f64, f64),
}

/// The perceptual error of `result` against `original`, which must be the same size: both
/// luminances filtered by `csf`, then compared in linear light, or after sRGB encoding when
/// `encoded` (which weighs errors in the shadows more, closer to how they are seen).
pub fn perceptual_error(
    original: &Image,
    result: &Image,
    csf: &Csf,
    encoded: bool,
    cancel: &CancelToken,
) -> Result<PerceptualError, Error> {
    let size = (original.width(), original.height());
    same_size(size, (result.width(), result.height()))?;
    let (a, b) = (luminance_plane(original), luminance_plane(result));
    let mean = (plane_mean(&a), plane_mean(&b));
    let (fa, fb) = (csf_filter(&a, csf, cancel)?, csf_filter(&b, csf, cancel)?);
    let encode = |v: f32| if encoded { linear_to_srgb(v.clamp(0.0, 1.0)) } else { v };
    let heat_data: Vec<f32> = fa
        .as_slice()
        .iter()
        .zip(fb.as_slice())
        .map(|(&x, &y)| {
            let d = encode(x) - encode(y);
            d * d
        })
        .collect();
    let heat = Plane::from_vec(size.0, size.1, heat_data).expect("same size");
    let mse = plane_mean(&heat);
    let psnr = if mse > 0.0 {
        10.0 * libm::log10(1.0 / mse)
    } else {
        f64::INFINITY
    };
    Ok(PerceptualError { mse, psnr, heat, mean })
}

/// The mean of a plane, summed row by row in `f64`.
fn plane_mean(plane: &Plane<f32>) -> f64 {
    if plane.is_empty() {
        return 0.0;
    }
    let total: f64 = plane
        .rows()
        .map(|row| row.iter().map(|&v| f64::from(v)).sum::<f64>())
        .sum();
    total / plane.len() as f64
}

/// Mean-tone preservation: the mean luminance of the result minus that of the original, linear
/// light. Error diffusion keeps it near 0; ordered dithers drift with the palette's spacing.
pub fn mean_tone(original: &Image, result: &Image) -> Result<f64, Error> {
    same_size((original.width(), original.height()), (result.width(), result.height()))?;
    Ok(plane_mean(&luminance_plane(result)) - plane_mean(&luminance_plane(original)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer, hash};

    fn gray(plane: Plane<f32>) -> Image {
        Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap()
    }

    #[test]
    fn kernels_sum_to_one_and_peak_in_the_middle() {
        let csf = Csf::default();
        let r = csf.radius();
        let k = nasanen_kernel(&csf, r);
        let side = 2 * r + 1;
        assert!((k.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        let centre = k[r * side + r];
        assert!(k.iter().all(|&v| v <= centre));
        assert!(k.iter().all(|&v| v >= -1e-9), "the PSF is positive");
    }

    #[test]
    fn filtering_keeps_flat_planes_and_the_mean() {
        let never = CancelToken::never();
        for model in [CsfModel::Nasanen, CsfModel::Gaussian] {
            let csf = Csf {
                model,
                ..Csf::default()
            };
            let flat = Plane::new(150, 70, 0.3f32);
            let out = csf_filter(&flat, &csf, &never).unwrap();
            assert!(out.as_slice().iter().all(|v| (v - 0.3).abs() < 1e-5), "{model:?}");
            // A checkerboard is above the eye's resolution at 40 pixels per degree: it filters
            // to its mean.
            let checker = Plane::from_fn(96, 80, |x, y| f32::from(u8::from((x + y) % 2 == 0)));
            let seen = csf_filter(&checker, &csf, &never).unwrap();
            let worst = seen.as_slice().iter().fold(0f32, |w, v| w.max((v - 0.5).abs()));
            assert!(worst < 0.02, "{model:?} {worst}");
        }
    }

    #[test]
    fn error_is_zero_for_identical_images_and_grows_with_noise() {
        let never = CancelToken::never();
        let base = Plane::from_fn(64, 48, |x, y| (x + y) as f32 / 110.0);
        let noisy = |amount: f32| {
            gray(Plane::from_fn(64, 48, |x, y| {
                base.get(x, y) + amount * (hash::to_unit(hash::coord(5, x, y, 0)) - 0.5)
            }))
        };
        let original = gray(base.clone());
        let csf = Csf::default();
        let same = perceptual_error(&original, &original, &csf, false, &never).unwrap();
        assert_eq!(same.mse, 0.0);
        assert!(same.psnr.is_infinite());
        let mut last = 0.0;
        for amount in [0.05, 0.2, 0.8] {
            let e = perceptual_error(&original, &noisy(amount), &csf, false, &never).unwrap();
            assert!(e.mse > last, "{amount}: {} after {last}", e.mse);
            last = e.mse;
        }
        // Noise the eye averages away counts for less than the same noise unfiltered would.
        let e = perceptual_error(&original, &noisy(0.8), &csf, false, &never).unwrap();
        assert!(e.mse < 0.8 * 0.8 / 12.0);
        assert!(matches!(
            perceptual_error(&original, &gray(Plane::new(3, 3, 0.0)), &csf, false, &never),
            Err(Error::Size { .. })
        ));
    }

    #[test]
    fn mean_tone_measures_the_shift() {
        let a = gray(Plane::new(8, 8, 0.25));
        let b = gray(Plane::from_fn(8, 8, |x, _| if x < 4 { 0.0 } else { 0.6 }));
        assert!((mean_tone(&a, &b).unwrap() - 0.05).abs() < 1e-6);
        assert_eq!(mean_tone(&a, &a).unwrap(), 0.0);
    }

    #[test]
    fn tiles_cover_odd_sizes() {
        let never = CancelToken::never();
        let csf = Csf::default();
        let plane = Plane::from_fn(301, 7, |x, y| ((x * 3 + y * 5) % 7) as f32 / 7.0);
        let out = csf_filter(&plane, &csf, &never).unwrap();
        let mean_in = plane_mean(&plane);
        let mean_out = plane_mean(&out);
        assert!((mean_in - mean_out).abs() < 0.01, "{mean_in} {mean_out}");
        assert!(out.as_slice().iter().all(|v| v.is_finite()));
    }
}
