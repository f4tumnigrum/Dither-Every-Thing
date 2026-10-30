use crate::transfer::{linear_to_srgb, linear_to_srgb_fast, srgb_to_linear};
use crate::{linear_to_oklab, oklab_to_linear};

/// The relative luminance of linear-light sRGB (Rec. 709 weights).
#[inline]
pub fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Where pixels are compared with palette colors and where quantization error spreads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Space {
    /// Linear light. Keeps the average luminance of the source.
    Linear,
    /// sRGB-encoded values, as most classic dithering tools work.
    #[default]
    Srgb,
    /// OKLab, a perceptual space.
    Oklab,
}

impl Space {
    pub const ALL: [Space; 3] = [Space::Linear, Space::Srgb, Space::Oklab];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Srgb => "srgb",
            Self::Oklab => "oklab",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|space| space.name() == name)
    }

    /// The coordinates of a linear-light color in this space.
    #[inline]
    pub fn color(self, rgb: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Linear => rgb,
            Self::Srgb => [
                linear_to_srgb_fast(rgb[0]),
                linear_to_srgb_fast(rgb[1]),
                linear_to_srgb_fast(rgb[2]),
            ],
            Self::Oklab => linear_to_oklab(rgb),
        }
    }

    /// The linear-light color at coordinates in this space: the inverse of [`Space::color`], up to
    /// the rounding of its fast sRGB curve.
    pub fn linear(self, c: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Linear => c,
            Self::Srgb => c.map(srgb_to_linear),
            Self::Oklab => oklab_to_linear(c),
        }
    }

    /// The tone (`0` black to `1` white) of a linear-light luminance in this space.
    #[inline]
    pub fn tone_of_luminance(self, y: f32) -> f32 {
        match self {
            Self::Linear => y,
            Self::Srgb => linear_to_srgb_fast(y),
            // The OKLab lightness of a gray: its l, m and s all equal y, and the L row sums to 1.
            Self::Oklab => libm::cbrtf(y),
        }
    }

    /// The tone of a linear-light color in this space, from its luminance.
    #[inline]
    pub fn tone(self, rgb: [f32; 3]) -> f32 {
        self.tone_of_luminance(luminance(rgb))
    }

    /// The exact counterpart of [`Space::tone_of_luminance`], for palette colors.
    pub fn tone_of_luminance_exact(self, y: f32) -> f32 {
        match self {
            Self::Srgb => linear_to_srgb(y),
            _ => self.tone_of_luminance(y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_tone_matches_oklab_lightness() {
        for y in [0.0, 0.05, 0.2, 0.5, 1.0] {
            let lightness = linear_to_oklab([y, y, y])[0];
            assert!((Space::Oklab.tone_of_luminance(y) - lightness).abs() < 1e-4);
        }
    }

    #[test]
    fn linear_inverts_color() {
        for space in Space::ALL {
            for rgb in [[0.0, 0.5, 1.0], [0.2, 0.02, 0.7]] {
                let back = space.linear(space.color(rgb));
                assert!(
                    rgb.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-4),
                    "{space:?} {back:?}"
                );
            }
        }
    }

    #[test]
    fn names_round_trip() {
        for space in Space::ALL {
            assert_eq!(Space::from_name(space.name()), Some(space));
        }
    }
}
