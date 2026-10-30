use dither_base::Plane;
use dither_base::par::{BAND_ROWS, for_each_band_zip};

fn kernel(sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i32;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|i| libm::expf(-((i * i) as f32) / (2.0 * sigma * sigma)))
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|w| w / total).collect()
}

/// The rows of `input` blurred along themselves by `k`, edges repeating the border pixel.
fn across(input: &Plane<f32>, k: &[f32]) -> Plane<f32> {
    let width = input.width() as usize;
    let radius = k.len() / 2;
    let mut out = Plane::new(input.width(), input.height(), 0.0f32);
    for_each_band_zip([out.as_mut_slice()], width, BAND_ROWS, |first, [band]| {
        let mut padded = vec![0.0f32; width + 2 * radius];
        for (i, out) in band.chunks_mut(width).enumerate() {
            let row = input.row((first + i) as u32);
            padded[..radius].fill(row[0]);
            padded[radius..radius + width].copy_from_slice(row);
            padded[radius + width..].fill(row[width - 1]);
            // One tap at a time across the whole row, which vectorizes.
            for (j, &w) in k.iter().enumerate() {
                for (o, v) in out.iter_mut().zip(&padded[j..]) {
                    *o += w * v;
                }
            }
        }
    });
    out
}

/// Blurs `across` down its columns by `k` and hands each blurred sample to `combine` with the
/// matching sample of `out`.
fn down(across: &Plane<f32>, k: &[f32], out: &mut [f32], combine: impl Fn(&mut f32, f32) + Sync + Send) {
    let (width, last) = (across.width() as usize, across.height() as usize - 1);
    let radius = k.len() / 2;
    for_each_band_zip([out], width, BAND_ROWS, |first, [band]| {
        let mut sum = vec![0.0f32; width];
        for (i, out) in band.chunks_mut(width).enumerate() {
            let y = first + i;
            sum.fill(0.0);
            for (j, &w) in k.iter().enumerate() {
                let source = (y + j).saturating_sub(radius).min(last);
                for (s, v) in sum.iter_mut().zip(across.row(source as u32)) {
                    *s += w * v;
                }
            }
            for (o, &b) in out.iter_mut().zip(&sum) {
                combine(o, b);
            }
        }
    });
}

/// A Gaussian blur with standard deviation `sigma` pixels. Edges repeat the border pixel.
pub fn blur(input: &Plane<f32>, sigma: f32) -> Plane<f32> {
    if sigma <= 0.0 {
        return input.clone();
    }
    let k = kernel(sigma);
    let mut out = Plane::new(input.width(), input.height(), 0.0f32);
    down(&across(input, &k), &k, out.as_mut_slice(), |o, b| *o = b);
    out
}

/// Unsharp masking: adds `amount` times the difference from a blur of `sigma`. Sharpening before
/// dithering keeps edges that the dots would otherwise smear.
pub fn unsharp(plane: &mut Plane<f32>, sigma: f32, amount: f32) {
    if amount == 0.0 || sigma <= 0.0 {
        return;
    }
    let k = kernel(sigma);
    let rows = across(plane, &k);
    down(&rows, &k, plane.as_mut_slice(), |v, b| *v += amount * (*v - b));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_flat_and_mean() {
        let flat = Plane::new(9, 9, 0.3f32);
        assert!(blur(&flat, 1.5).as_slice().iter().all(|v| (v - 0.3).abs() < 1e-5));
        let spot = Plane::from_fn(31, 31, |x, y| if (x, y) == (15, 15) { 1.0 } else { 0.0 });
        let total: f32 = blur(&spot, 2.0).as_slice().iter().sum();
        assert!((total - 1.0).abs() < 1e-4);
    }

    #[test]
    fn unsharp_steepens_an_edge() {
        let mut edge = Plane::from_fn(16, 1, |x, _| if x < 8 { 0.2 } else { 0.8 });
        unsharp(&mut edge, 1.0, 1.0);
        assert!(edge.get(7, 0) < 0.2 && edge.get(8, 0) > 0.8);
    }

    /// The blur the banded passes must match: one clamped sum per sample.
    fn plain(input: &Plane<f32>, sigma: f32) -> Plane<f32> {
        let k = kernel(sigma);
        let radius = (k.len() / 2) as i64;
        let (w, h) = (i64::from(input.width()), i64::from(input.height()));
        let taps = |at: &dyn Fn(i64) -> f32, centre: i64| {
            k.iter()
                .enumerate()
                .fold(0.0, |sum, (i, kw)| sum + kw * at(centre + i as i64 - radius))
        };
        let across = Plane::from_fn(input.width(), input.height(), |x, y| {
            taps(&|x| input.get(x.clamp(0, w - 1) as u32, y), i64::from(x))
        });
        Plane::from_fn(input.width(), input.height(), |x, y| {
            taps(&|y| across.get(x, y.clamp(0, h - 1) as u32), i64::from(y))
        })
    }

    #[test]
    fn banded_blur_matches_a_plain_one() {
        // Wider than the kernel and narrower, and taller than a band.
        for (w, h) in [(37, 41), (3, 20), (1, 1)] {
            let input = Plane::from_fn(w, h, |x, y| ((x * 7 + y * 13) % 11) as f32 / 10.0);
            for sigma in [0.6, 1.0, 2.5] {
                assert_eq!(blur(&input, sigma), plain(&input, sigma), "{w}×{h} σ {sigma}");
            }
        }
    }
}
