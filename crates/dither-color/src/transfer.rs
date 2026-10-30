//! The sRGB transfer curve (IEC 61966-2-1).

use std::sync::LazyLock;

/// sRGB-encoded to linear light. Odd around 0, so out-of-range values keep their sign.
pub fn srgb_to_linear(v: f32) -> f32 {
    let a = v.abs();
    let linear = if a <= 0.040_45 {
        a / 12.92
    } else {
        libm::powf((a + 0.055) / 1.055, 2.4)
    };
    linear.copysign(v)
}

/// Linear light to sRGB-encoded. Odd around 0, so out-of-range values keep their sign.
pub fn linear_to_srgb(v: f32) -> f32 {
    let a = v.abs();
    let encoded = if a <= 0.003_130_8 {
        a * 12.92
    } else {
        1.055 * libm::powf(a, 1.0 / 2.4) - 0.055
    };
    encoded.copysign(v)
}

static DECODE_U8: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)));

static DECODE_U16: LazyLock<Box<[f32]>> =
    LazyLock::new(|| (0..=u16::MAX).map(|i| srgb_to_linear(f32::from(i) / 65535.0)).collect());

const ENCODE_STEPS: usize = 4096;

static ENCODE: LazyLock<Box<[f32]>> = LazyLock::new(|| {
    (0..=ENCODE_STEPS)
        .map(|i| linear_to_srgb(i as f32 / ENCODE_STEPS as f32))
        .collect()
});

/// An 8-bit sRGB code value to linear light.
#[inline]
pub fn decode_u8(v: u8) -> f32 {
    DECODE_U8[v as usize]
}

/// A 16-bit sRGB code value to linear light.
#[inline]
pub fn decode_u16(v: u16) -> f32 {
    DECODE_U16[v as usize]
}

/// Linear light to the nearest 8-bit sRGB code value, clamping to `0..=1` first.
pub fn encode_u8(v: f32) -> u8 {
    (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8
}

/// [`linear_to_srgb`] from a table, for whole images. Within 2e-5 of the exact curve on `0..=1`;
/// values outside that range take the exact path.
#[inline]
pub fn linear_to_srgb_fast(v: f32) -> f32 {
    if !(0.0..=1.0).contains(&v) {
        return linear_to_srgb(v);
    }
    let x = v * ENCODE_STEPS as f32;
    let i = (x as usize).min(ENCODE_STEPS - 1);
    let t = x - i as f32;
    let (a, b) = (ENCODE[i], ENCODE[i + 1]);
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_code_value() {
        for i in 0..=255u8 {
            assert_eq!(encode_u8(decode_u8(i)), i);
        }
    }

    #[test]
    fn known_points() {
        assert!((srgb_to_linear(0.5) - 0.214_041_14).abs() < 1e-6);
        assert!((linear_to_srgb(0.214_041_14) - 0.5).abs() < 1e-6);
        assert_eq!(srgb_to_linear(-0.5), -srgb_to_linear(0.5));
    }

    #[test]
    fn fast_encode_is_close() {
        let worst = (0..=100_000).map(|i| i as f32 / 100_000.0).fold(0f32, |worst, v| {
            worst.max((linear_to_srgb_fast(v) - linear_to_srgb(v)).abs())
        });
        assert!(worst < 2e-5, "worst {worst}");
    }
}
