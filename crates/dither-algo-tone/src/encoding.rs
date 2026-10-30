//! The values a tone control is defined on, and tables that run a function on encoded values
//! straight from linear light.

use dither_color::transfer::{linear_to_srgb, linear_to_srgb_fast, srgb_to_linear};

/// The values an adjustment works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Encoding {
    /// sRGB-encoded values, as photo editors show and adjust them.
    #[default]
    Srgb,
    /// Linear light, as the engine stores it.
    Linear,
}

impl Encoding {
    pub const ALL: [Encoding; 2] = [Encoding::Srgb, Encoding::Linear];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::Linear => "linear",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }

    /// Linear light to this encoding, from a table for sRGB (within 2e-5 of the exact curve).
    #[inline]
    pub fn encode(self, linear: f32) -> f32 {
        match self {
            Self::Srgb => linear_to_srgb_fast(linear),
            Self::Linear => linear,
        }
    }

    /// [`Encoding::encode`] with the exact curve, for the few values a table is built from.
    #[inline]
    pub fn encode_exact(self, linear: f32) -> f32 {
        match self {
            Self::Srgb => linear_to_srgb(linear),
            Self::Linear => linear,
        }
    }

    /// This encoding to linear light.
    #[inline]
    pub fn decode(self, v: f32) -> f32 {
        match self {
            Self::Srgb => srgb_to_linear(v),
            Self::Linear => v,
        }
    }
}

/// Intervals in a [`Lut1`]. Grid points fall on the bin edges of 4096-bin histograms, so a
/// piecewise-linear map over those bins is tabulated exactly.
pub(crate) const LUT_STEPS: usize = 4096;

/// A function on encoded values in `0..=1`, tabulated with its result already decoded to linear
/// light, so applying it costs one table encode and one interpolation instead of two `powf`.
/// Inputs outside `0..=1` take the end values, as curves and levels hold their ends.
#[derive(Debug, Clone)]
pub(crate) struct Lut1 {
    encoding: Encoding,
    table: Box<[f32]>,
}

impl Lut1 {
    pub fn new(encoding: Encoding, f: impl Fn(f32) -> f32) -> Self {
        let table = (0..=LUT_STEPS)
            .map(|i| encoding.decode(f(i as f32 / LUT_STEPS as f32)))
            .collect();
        Self { encoding, table }
    }

    /// The function at the encoded value of `linear`, in linear light.
    #[inline]
    pub fn apply(&self, linear: f32) -> f32 {
        self.at(self.encoding.encode(linear))
    }

    /// The function at encoded value `e`, in linear light.
    #[inline]
    pub fn at(&self, e: f32) -> f32 {
        let x = e.clamp(0.0, 1.0) * LUT_STEPS as f32;
        let i = (x as usize).min(LUT_STEPS - 1);
        let t = x - i as f32;
        let (a, b) = (self.table[i], self.table[i + 1]);
        a + (b - a) * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_table_round_trips() {
        for encoding in Encoding::ALL {
            let lut = Lut1::new(encoding, |e| e);
            let worst = (0..=1000)
                .map(|i| i as f32 / 1000.0)
                .fold(0f32, |worst, v| worst.max((lut.apply(v) - v).abs()));
            assert!(worst < 1e-4, "{encoding:?}: {worst}");
        }
    }

    #[test]
    fn names_round_trip() {
        for encoding in Encoding::ALL {
            assert_eq!(Encoding::from_name(encoding.name()), Some(encoding));
        }
        assert!((Encoding::Srgb.decode(Encoding::Srgb.encode_exact(0.2)) - 0.2).abs() < 1e-6);
    }
}
