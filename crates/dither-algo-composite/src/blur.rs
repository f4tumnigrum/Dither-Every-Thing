//! A separable Gaussian blur for feathering masks.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Plane};

use crate::{BAND, Error};

/// Normalized Gaussian weights out to three standard deviations.
fn kernel(sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil().max(1.0) as i32;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|i| libm::expf(-((i * i) as f32) / (2.0 * sigma * sigma)))
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|w| w / total).collect()
}

/// `input` blurred with a Gaussian of standard deviation `sigma` pixels, edges repeating the
/// border. Each output sample sums its taps in the same order, whatever the banding.
pub(crate) fn gaussian(input: &Plane<f32>, sigma: f32, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    if sigma <= 0.0 || input.is_empty() {
        return Ok(input.clone());
    }
    let k = kernel(sigma);
    let radius = k.len() / 2;
    let (w, h) = (input.width() as usize, input.height() as usize);

    let mut across = Plane::new(input.width(), input.height(), 0.0f32);
    try_for_each_band(across.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        let mut padded = vec![0.0f32; w + 2 * radius];
        for (i, out) in band.chunks_mut(w).enumerate() {
            let row = input.row((first + i) as u32);
            padded[..radius].fill(row[0]);
            padded[radius..radius + w].copy_from_slice(row);
            padded[radius + w..].fill(row[w - 1]);
            for (j, &weight) in k.iter().enumerate() {
                for (o, v) in out.iter_mut().zip(&padded[j..]) {
                    *o += weight * v;
                }
            }
        }
        Ok::<(), Error>(())
    })?;

    let mut out = Plane::new(input.width(), input.height(), 0.0f32);
    try_for_each_band(out.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, out) in band.chunks_mut(w).enumerate() {
            let y = first + i;
            for (j, &weight) in k.iter().enumerate() {
                let source = (y + j).saturating_sub(radius).min(h - 1);
                for (o, v) in out.iter_mut().zip(across.row(source as u32)) {
                    *o += weight * v;
                }
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_flat_planes_and_the_sum() {
        let never = CancelToken::never();
        let flat = Plane::new(9, 7, 0.25f32);
        let blurred = gaussian(&flat, 2.0, &never).unwrap();
        assert!(blurred.as_slice().iter().all(|v| (v - 0.25).abs() < 1e-6));
        let dot = Plane::from_fn(41, 41, |x, y| f32::from(u8::from(x == 20 && y == 20)));
        let spread = gaussian(&dot, 3.0, &never).unwrap();
        let sum: f32 = spread.as_slice().iter().sum();
        assert!((sum - 1.0).abs() < 1e-4, "{sum}");
        assert!(spread.get(20, 20) < 0.1 && spread.get(20, 20) > spread.get(23, 20));
    }
}
