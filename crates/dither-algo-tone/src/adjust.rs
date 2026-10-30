//! The fixed tone stage of the classic recipe (`dither-engine`), kept as it was: stretch, contrast,
//! brightness, gamma and invert on samples in `0..=1`, in whatever space the caller works in.

/// Adjustments applied by [`adjust`], in field order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjust {
    /// Stretch so these fractions of samples clip at black and at white, e.g. `(0.005, 0.005)`.
    pub normalize: Option<(f32, f32)>,
    /// `-1` flattens to mid-gray, `0` leaves alone, towards `1` steepens around mid-gray.
    pub contrast: f32,
    /// Added after contrast, `-1..=1`.
    pub brightness: f32,
    /// Above 1 lifts midtones, below 1 darkens them.
    pub gamma: f32,
    pub invert: bool,
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            normalize: None,
            contrast: 0.0,
            brightness: 0.0,
            gamma: 1.0,
            invert: false,
        }
    }
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }
}

/// The contrast slope for a setting in `-1..=1`.
fn slope(contrast: f32) -> f32 {
    let c = contrast.clamp(-1.0, 1.0);
    if c >= 0.0 { 1.0 / (1.0 - 0.99 * c) } else { 1.0 + c }
}

/// Applies `a` to `samples` in place and clamps them to `0..=1`.
pub fn adjust(samples: &mut [f32], a: &Adjust) {
    let range = levels(&[samples], a);
    apply(samples, a, range);
}

/// The black and white points [`apply`] stretches to, from all the given sample sets together, so
/// that the channels of a color image stretch alike.
pub fn levels(sets: &[&[f32]], a: &Adjust) -> (f32, f32) {
    match a.normalize {
        Some((dark, light)) => percentiles(sets, dark, light),
        None => (0.0, 1.0),
    }
}

/// Applies `a` with black and white points from [`levels`], and clamps to `0..=1`.
#[expect(
    clippy::float_cmp,
    reason = "the power is skipped only when it is exactly the identity"
)]
pub fn apply(samples: &mut [f32], a: &Adjust, (low, high): (f32, f32)) {
    let (low, stretch) = if high - low > 1e-6 {
        (low, 1.0 / (high - low))
    } else {
        (0.0, 1.0)
    };
    let k = slope(a.contrast);
    let exponent = 1.0 / a.gamma.max(1e-3);
    for v in samples.iter_mut() {
        let mut x = (*v - low) * stretch;
        x = (x - 0.5) * k + 0.5 + a.brightness;
        x = x.clamp(0.0, 1.0);
        if exponent != 1.0 {
            x = libm::powf(x, exponent);
        }
        if a.invert {
            x = 1.0 - x;
        }
        *v = x;
    }
}

const BINS: usize = 4096;

/// The samples below which `dark` and above which `light` of all samples fall, from a histogram.
pub fn percentiles(sets: &[&[f32]], dark: f32, light: f32) -> (f32, f32) {
    let n: usize = sets.iter().map(|s| s.len()).sum();
    if n == 0 {
        return (0.0, 1.0);
    }
    let mut histogram = vec![0usize; BINS];
    for &v in sets.iter().flat_map(|s| s.iter()) {
        histogram[((v.clamp(0.0, 1.0) * (BINS - 1) as f32) + 0.5) as usize] += 1;
    }
    let find = |target: usize, bins: &mut dyn Iterator<Item = usize>| {
        let mut seen = 0;
        for bin in bins {
            seen += histogram[bin];
            if seen > target {
                return bin as f32 / (BINS - 1) as f32;
            }
        }
        0.0
    };
    let low = find((n as f32 * dark.clamp(0.0, 0.5)) as usize, &mut (0..BINS));
    let high = find((n as f32 * light.clamp(0.0, 0.5)) as usize, &mut (0..BINS).rev());
    (low, high.max(low))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_leaves_samples() {
        let mut samples = vec![0.0, 0.25, 0.5, 1.0];
        adjust(&mut samples, &Adjust::default());
        assert_eq!(samples, [0.0, 0.25, 0.5, 1.0]);
    }

    #[test]
    fn normalize_stretches_to_full_range() {
        let mut samples: Vec<f32> = (0..=100).map(|i| 0.3 + 0.4 * i as f32 / 100.0).collect();
        adjust(
            &mut samples,
            &Adjust {
                normalize: Some((0.0, 0.0)),
                ..Adjust::default()
            },
        );
        assert!(
            samples[0] < 0.001 && samples[100] > 0.999,
            "{} {}",
            samples[0],
            samples[100]
        );
    }

    #[test]
    fn contrast_invert_and_gamma() {
        let mut samples = vec![0.25, 0.5, 0.75];
        adjust(
            &mut samples,
            &Adjust {
                contrast: -1.0,
                ..Adjust::default()
            },
        );
        assert_eq!(samples, [0.5, 0.5, 0.5]);
        let mut samples = vec![0.25];
        adjust(
            &mut samples,
            &Adjust {
                invert: true,
                gamma: 2.0,
                ..Adjust::default()
            },
        );
        assert!((samples[0] - 0.5).abs() < 1e-6);
    }
}
