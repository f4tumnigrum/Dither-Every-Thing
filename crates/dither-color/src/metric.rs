//! Ways to measure how different two colors look (design §9.2, §8.2).

use crate::lab::{ciede2000, linear_to_lab};
use crate::linear_to_oklab;
use crate::transfer::linear_to_srgb;

/// How much more a lightness difference counts than a hue or chroma one under
/// [`Metric::LuminanceWeighted`].
pub const LIGHTNESS_WEIGHT: f32 = 2.0;

/// How [`Metric::Redmean`] scales the mean red: Riemersma's formula on 8-bit values divides it by
/// 256 where the channels go to 255.
const REDMEAN_K: f32 = 255.0 / 256.0;

/// A color difference. Each metric measures in its own coordinates ([`Metric::coords`]); searches
/// compare [`Metric::cost`], which orders like the difference, and [`Metric::distance`] reports it
/// on a common scale where 1 is about the smallest difference people notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Metric {
    /// Euclidean distance between sRGB-encoded values: what most classic tools use.
    Rgb,
    /// Thiadmer Riemersma's "redmean" weighting of sRGB differences (compuphase.com, "Colour
    /// metric", 2008): red and blue count more or less depending on how red the pair is. Cheap and
    /// closer to perception than plain RGB.
    Redmean,
    /// Euclidean distance in OKLab (Ottosson, 2020): perceptual and cheap. The default.
    #[default]
    Oklab,
    /// CIEDE2000 (CIE 142-2001) on CIELAB with a D65 white: the most faithful and the slowest.
    Ciede2000,
    /// OKLab with lightness differences counted [`LIGHTNESS_WEIGHT`] times, so tone is matched before
    /// hue: dithered results keep the light and shade of the source.
    LuminanceWeighted,
}

impl Metric {
    pub const ALL: [Metric; 5] = [
        Metric::Rgb,
        Metric::Redmean,
        Metric::Oklab,
        Metric::Ciede2000,
        Metric::LuminanceWeighted,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::Redmean => "redmean",
            Self::Oklab => "oklab",
            Self::Ciede2000 => "ciede2000",
            Self::LuminanceWeighted => "luminance",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Redmean => "Weighted RGB (redmean)",
            Self::Oklab => "OKLab",
            Self::Ciede2000 => "CIEDE2000",
            Self::LuminanceWeighted => "Lightness first",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// Whether the cost is a squared Euclidean distance in [`Metric::coords`].
    pub const fn is_euclidean(self) -> bool {
        matches!(self, Self::Rgb | Self::Oklab | Self::LuminanceWeighted)
    }

    /// Where this metric measures a linear-light color: sRGB-encoded values for the RGB metrics,
    /// OKLab (lightness scaled for [`Metric::LuminanceWeighted`]) or CIELAB.
    #[inline]
    pub fn coords(self, [r, g, b]: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Rgb | Self::Redmean => [linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b)],
            Self::Oklab => linear_to_oklab([r, g, b]),
            Self::Ciede2000 => linear_to_lab([r, g, b]),
            Self::LuminanceWeighted => {
                let [l, a, b] = linear_to_oklab([r, g, b]);
                [LIGHTNESS_WEIGHT * l, a, b]
            }
        }
    }

    /// A value that orders like the difference between two colors given in [`Metric::coords`]: the
    /// squared distance, or ΔE₀₀ itself for CIEDE2000. Computed the same way everywhere, so every
    /// search breaks ties identically.
    #[inline]
    pub fn cost(self, a: [f32; 3], b: [f32; 3]) -> f64 {
        match self {
            Self::Rgb | Self::Oklab | Self::LuminanceWeighted => f64::from(squared(a, b)),
            Self::Redmean => {
                let (dr, dg, db) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
                let mean_red = (a[0] + b[0]) * 0.5;
                let (wr, wb) = (2.0 + mean_red * REDMEAN_K, 2.0 + (1.0 - mean_red) * REDMEAN_K);
                f64::from(wr * dr * dr + 4.0 * dg * dg + wb * db * db)
            }
            Self::Ciede2000 => ciede2000(a.map(f64::from), b.map(f64::from)),
        }
    }

    /// The difference for a cost, on the common scale of [`Metric::distance`].
    pub fn scale(self, cost: f64) -> f32 {
        let distance = match self {
            Self::Rgb | Self::Redmean => libm::sqrt(cost) * 255.0,
            Self::Oklab | Self::LuminanceWeighted => libm::sqrt(cost) * 100.0,
            Self::Ciede2000 => cost,
        };
        distance as f32
    }

    /// The difference between two linear-light colors on a scale where 1 is about a just
    /// noticeable difference: ΔE₀₀ for CIEDE2000, 100 × the OKLab distance, and 8-bit code values
    /// for the RGB metrics.
    pub fn distance(self, a: [f32; 3], b: [f32; 3]) -> f32 {
        self.scale(self.cost(self.coords(a), self.coords(b)))
    }
}

/// The squared Euclidean distance, summed in channel order.
#[inline(always)]
pub(crate) fn squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (d0, d1, d2) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    d0 * d0 + d1 * d1 + d2 * d2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb8;

    #[test]
    fn names_round_trip() {
        for metric in Metric::ALL {
            assert_eq!(Metric::from_name(metric.name()), Some(metric));
        }
    }

    #[test]
    fn distances_on_a_common_scale() {
        let (black, white) = (Rgb8::BLACK.linear(), Rgb8::WHITE.linear());
        let close = |a: f32, b: f32, tolerance: f32| (a - b).abs() < tolerance;
        assert!(close(Metric::Rgb.distance(black, white), 255.0 * 3f32.sqrt(), 1e-2));
        // Riemersma: black to white is sqrt(2 + 4 + 3 - 1/256 ... ) × 255 with the mean red at 127.5.
        let redmean = ((2.0 + 0.5 * REDMEAN_K) + 4.0 + (2.0 + 0.5 * REDMEAN_K)).sqrt() * 255.0;
        assert!(close(Metric::Redmean.distance(black, white), redmean, 1e-2));
        assert!(close(Metric::Oklab.distance(black, white), 100.0, 1e-2));
        assert!(close(Metric::LuminanceWeighted.distance(black, white), 200.0, 2e-2));
        assert!(close(Metric::Ciede2000.distance(black, white), 100.0, 1e-2));
        for metric in Metric::ALL {
            assert!(metric.distance(white, white).abs() < 1e-3, "{metric:?}");
        }
    }

    #[test]
    fn lightness_first_prefers_the_same_tone() {
        // A mid gray is closer in tone to a saturated color of its lightness than to a lighter gray.
        let gray = linear_to_oklab([0.2, 0.2, 0.2]);
        let candidates = [[gray[0], 0.09, 0.0], [gray[0] + 0.06, 0.0, 0.0]];
        let pick = |metric: Metric| {
            let scale = |c: [f32; 3]| match metric {
                Metric::LuminanceWeighted => [LIGHTNESS_WEIGHT * c[0], c[1], c[2]],
                _ => c,
            };
            let q = scale(gray);
            let costs = candidates.map(|c| metric.cost(q, scale(c)));
            usize::from(costs[1] < costs[0])
        };
        assert_eq!(pick(Metric::Oklab), 1);
        assert_eq!(pick(Metric::LuminanceWeighted), 0);
    }
}
