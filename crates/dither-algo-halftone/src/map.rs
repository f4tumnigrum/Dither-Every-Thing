use std::sync::Arc;

use dither_base::hash;

/// Where an ordered method takes its thresholds: a value in `0..65536` per pixel, compared with how
/// far a tone lies between its two nearest levels. Low thresholds light up first.
#[derive(Debug, Clone, PartialEq)]
pub enum Map {
    /// One threshold everywhere. `32768` quantizes to the nearest level.
    Constant(u16),
    /// A tile repeated across the image: Bayer, clustered dots, blue noise or a user's image.
    Matrix(Arc<Matrix>),
    /// White noise from a seed, different in every frame.
    WhiteNoise { seed: u64, frame: u32 },
    /// Interleaved gradient noise (Jimenez, 2014), shifted in every frame.
    Ign { frame: u32 },
}

/// Every threshold field an ordered method can take: the [`Map`]s, and fields with no tile or that
/// change how thresholds are read. Kept apart from [`Map`] so code that matches on [`Map`] keeps
/// compiling.
#[derive(Debug, Clone, PartialEq)]
pub enum Mask {
    Map(Map),
    /// Triangular-PDF (TPDF) white noise, as audio dither uses: the sum of two independent uniform
    /// values, spanning one level either way, added before rounding to the nearest level. Unlike
    /// a threshold between two levels, its noise is the same at every tone and the average is
    /// exact between levels; tones on the darkest and lightest levels stay clean, and those within
    /// a level of them come out a little away from the end. Suits ramps with many levels, such as
    /// removing banding. [`Mask::at`] gives the noise's mean, `(n + 1) / 2`.
    Tpdf {
        seed: u64,
        frame: u32,
    },
    /// Roberts' R2 low-discrepancy dither mask (2018): `T(α₁x + α₂y mod 1)` with `α` from the
    /// plastic number and a triangle wave `T`. Computed in 32-bit fixed point, so it is exact
    /// everywhere and needs no texture. Frames advance every threshold by the golden ratio.
    R2 {
        frame: u32,
    },
    /// Spatiotemporal blue noise: a blue-noise tile whose thresholds all advance by the golden
    /// ratio (mod 1) each frame. See [`Mask::spatiotemporal`].
    SpatioTemporal {
        matrix: Arc<Matrix>,
        frame: u32,
    },
    /// Parallel lines at an angle that thicken as tones darken.
    LineScreen(LineScreen),
}

impl From<Map> for Mask {
    fn from(map: Map) -> Self {
        Self::Map(map)
    }
}

/// A line screen in fixed point: lines `period` pixels apart, at `angle` degrees from horizontal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineScreen {
    /// Phase steps per pixel along x and y, in units of `2⁻³²` periods.
    step: [u32; 2],
}

impl LineScreen {
    /// Lines `period` pixels apart (at least 1) whose direction is `angle` degrees from horizontal.
    pub fn new(period: f32, angle: f32) -> Self {
        let period = f64::from(period.max(1.0));
        let radians = f64::from(angle).to_radians();
        // The phase grows across the lines: along the normal (−sin, cos) of their direction.
        let per = |v: f64| (v / period * 4_294_967_296.0).round() as i64 as u32;
        Self {
            step: [per(-libm::sin(radians)), per(libm::cos(radians))],
        }
    }

    /// The threshold at `(x, y)`: lowest midway between lines, highest on them.
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> u16 {
        let phase = x.wrapping_mul(self.step[0]).wrapping_add(y.wrapping_mul(self.step[1]));
        let tri = if phase & 0x8000_0000 == 0 { phase } else { !phase };
        // The line sits where the phase passes 0, so it is the last to turn light.
        (!(tri >> 15)) as u16
    }
}

/// `2³² / g` and `2³² / g²` for the plastic number `g` (the real root of `x³ = x + 1`).
const R2_STEP: [u32; 2] = [3_242_174_889, 2_447_445_414];
/// `2³² / φ`, the golden ratio's step in 32-bit fixed point, which spreads a pixel's thresholds
/// over frames as evenly as any sequence can.
const GOLDEN_32: u32 = 2_654_435_769;
/// `2¹⁶ / φ`.
const GOLDEN_16: u16 = 40_503;

/// The R2 threshold at `(x, y)` in `frame`.
#[inline]
pub(crate) fn r2(x: u32, y: u32, frame: u32) -> u16 {
    let z = x
        .wrapping_mul(R2_STEP[0])
        .wrapping_add(y.wrapping_mul(R2_STEP[1]))
        .wrapping_add(frame.wrapping_mul(GOLDEN_32));
    // T(z) = 2z below a half, 2 − 2z above.
    let tri = if z & 0x8000_0000 == 0 { z } else { !z };
    (tri >> 15) as u16
}

/// The TPDF threshold at `(x, y)` in `frame`: the mean of two 16-bit halves of one hash.
#[inline]
pub(crate) fn tpdf(seed: u64, x: u32, y: u32, frame: u32) -> u16 {
    let h = hash::coord(seed, x, y, frame);
    (((h >> 48) + ((h >> 32) & 0xffff)) >> 1) as u16
}

/// The shape a clustered-dot cell grows in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
    Round,
    Diamond,
    Square,
    Line,
}

/// A tile of thresholds, indexed modulo its size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Matrix {
    width: u32,
    height: u32,
    thresholds: Vec<u16>,
}

/// The threshold of `rank` among `count`, centred in its slot: `(2·rank + 1) / (2·count)` of 65536.
fn threshold(rank: u32, count: u32) -> u16 {
    (((2 * u64::from(rank) + 1) << 15) / u64::from(count)) as u16
}

impl Matrix {
    /// Thresholds as they are, such as a [`ThresholdMap`](dither_base::ThresholdMap) from a user's
    /// image or another node.
    ///
    /// # Panics
    /// If the size is 0 or does not match `thresholds`.
    pub fn from_thresholds(width: u32, height: u32, thresholds: Vec<u16>) -> Self {
        assert!(
            width > 0 && height > 0 && thresholds.len() == width as usize * height as usize,
            "{} thresholds for {width}×{height}",
            thresholds.len()
        );
        Self {
            width,
            height,
            thresholds,
        }
    }

    /// The thresholds of a [`ThresholdMap`](dither_base::ThresholdMap), or `None` if it is empty.
    pub fn from_map(map: &dither_base::ThresholdMap) -> Option<Self> {
        let plane = &map.thresholds;
        (!plane.is_empty()).then(|| Self::from_thresholds(plane.width(), plane.height(), plane.as_slice().to_vec()))
    }

    /// From a permutation of `0..width·height`: rank 0 lights up first.
    ///
    /// # Panics
    /// If `ranks` is not such a permutation.
    pub fn from_ranks(width: u32, height: u32, ranks: &[u32]) -> Self {
        let count = width * height;
        assert!(
            count > 0 && ranks.len() == count as usize,
            "{} ranks for {width}×{height}",
            ranks.len()
        );
        let mut seen = vec![false; ranks.len()];
        for &rank in ranks {
            assert!(
                rank < count && !std::mem::replace(&mut seen[rank as usize], true),
                "not a permutation"
            );
        }
        Self {
            width,
            height,
            thresholds: ranks.iter().map(|&r| threshold(r, count)).collect(),
        }
    }

    /// Ranks pixels by value, lowest first; equal values keep reading order. Turns any image into a map.
    pub fn from_values(width: u32, height: u32, values: &[f32]) -> Self {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|&a, &b| values[a].total_cmp(&values[b]).then(a.cmp(&b)));
        let mut ranks = vec![0u32; values.len()];
        for (rank, &i) in order.iter().enumerate() {
            ranks[i] = rank as u32;
        }
        Self::from_ranks(width, height, &ranks)
    }

    /// The Bayer matrix of size `2^order` (Bayer, 1973), for `order` 1 to 8.
    ///
    /// # Panics
    /// If `order` is outside `1..=8`.
    pub fn bayer(order: u32) -> Self {
        assert!((1..=8).contains(&order), "Bayer order {order}");
        let size = 1u32 << order;
        // Bit b of x and y picks a digit of [[0, 2], [3, 1]]; the lowest bits give the highest digit.
        let ranks: Vec<u32> = (0..size * size)
            .map(|i| {
                let (x, y) = (i % size, i / size);
                (0..order).fold(0, |rank, bit| {
                    let (xb, yb) = ((x >> bit) & 1, (y >> bit) & 1);
                    let digit = ((xb ^ yb) << 1) | yb;
                    rank | digit << (2 * (order - 1 - bit))
                })
            })
            .collect();
        Self::from_ranks(size, size, &ranks)
    }

    /// A clustered-dot cell of `size`×`size` that grows a dark `spot` in the middle as tones darken.
    ///
    /// # Panics
    /// If `size` is outside `2..=64`.
    pub fn clustered(size: u32, spot: Spot) -> Self {
        assert!((2..=64).contains(&size), "dot size {size}");
        let centre = |i: u32| (i as f32 + 0.5) / size as f32 * 2.0 - 1.0;
        // Pixels far from the centre turn light first.
        let distance: Vec<f32> = (0..size * size)
            .map(|i| {
                let (u, v) = (centre(i % size), centre(i / size));
                match spot {
                    Spot::Round => u * u + v * v,
                    Spot::Diamond => u.abs() + v.abs(),
                    Spot::Square => u.abs().max(v.abs()),
                    Spot::Line => v.abs(),
                }
            })
            .map(|d| -d)
            .collect();
        Self::from_values(size, size, &distance)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn thresholds(&self) -> &[u16] {
        &self.thresholds
    }

    #[inline]
    pub fn at(&self, x: u32, y: u32) -> u16 {
        self.thresholds[((y % self.height) * self.width + x % self.width) as usize]
    }
}

#[inline]
fn fract(v: f32) -> f32 {
    v - v.floor()
}

/// Interleaved gradient noise. The frame shifts the pattern by Jimenez's 5.588238 pixels.
#[inline]
pub(crate) fn ign(x: u32, y: u32, frame: u32) -> u16 {
    let shift = 5.588_238 * (frame % 64) as f32;
    let (x, y) = (x as f32 + shift, y as f32 + shift);
    (fract(52.982_918 * fract(0.067_110_56 * x + 0.005_837_15 * y)) * 65536.0) as u16
}

impl Map {
    /// Calls `run` with this map as a plain function, so loops over pixels are compiled per map.
    pub(crate) fn with<R>(&self, run: impl MapRun<R>) -> R {
        match self {
            Map::Constant(t) => {
                let t = *t;
                run.run(move |_, _| t)
            }
            Map::Matrix(matrix) => run.run(|x, y| matrix.at(x, y)),
            Map::WhiteNoise { seed, frame } => {
                let (seed, frame) = (*seed, *frame);
                run.run(move |x, y| hash::to_u16(hash::coord(seed, x, y, frame)))
            }
            Map::Ign { frame } => {
                let frame = *frame;
                run.run(move |x, y| ign(x, y, frame))
            }
        }
    }

    /// The threshold at `(x, y)`.
    pub fn at(&self, x: u32, y: u32) -> u16 {
        self.with(At(x, y))
    }
}

struct At(u32, u32);

impl MapRun<u16> for At {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> u16 {
        threshold(self.0, self.1)
    }
}

impl Mask {
    /// Spatiotemporal blue noise from a blue-noise tile.
    ///
    /// Each frame adds `frame / φ` (mod 1) to every threshold. Over frames, a pixel's thresholds
    /// then form a golden-ratio (Weyl) sequence: whatever its first threshold, any run of frames
    /// covers `0..1` as evenly as a sequence can (the three-distance theorem), so a pixel's
    /// on-fraction over a few frames tracks its tone closely and displays that blend frames show
    /// the tone without crawl. Within a frame, the lit pixels are those whose ranks fall in one
    /// interval of the tile's ranking; void-and-cluster keeps both ends of such an interval
    /// evenly spread, so every frame stays blue. Wolfe et al. (2022) use the same golden-ratio
    /// animation as a strong baseline for their optimized masks, which need hours to build.
    pub fn spatiotemporal(matrix: Arc<Matrix>, frame: u32) -> Self {
        Self::SpatioTemporal { matrix, frame }
    }

    /// Whether thresholds are read as noise added before rounding rather than as a split.
    pub(crate) fn is_tpdf(&self) -> bool {
        matches!(self, Mask::Tpdf { .. })
    }

    /// Calls `run` with this mask as a plain function, so loops over pixels are compiled per mask.
    pub(crate) fn with<R>(&self, run: impl MapRun<R>) -> R {
        match self {
            Mask::Map(map) => map.with(run),
            Mask::Tpdf { seed, frame } => {
                let (seed, frame) = (*seed, *frame);
                run.run(move |x, y| tpdf(seed, x, y, frame))
            }
            Mask::R2 { frame } => {
                let frame = *frame;
                run.run(move |x, y| r2(x, y, frame))
            }
            Mask::SpatioTemporal { matrix, frame } => {
                let shift = (*frame as u16).wrapping_mul(GOLDEN_16);
                run.run(move |x, y| matrix.at(x, y).wrapping_add(shift))
            }
            Mask::LineScreen(screen) => {
                let screen = *screen;
                run.run(move |x, y| screen.at(x, y))
            }
        }
    }

    /// The threshold at `(x, y)`.
    pub fn at(&self, x: u32, y: u32) -> u16 {
        self.with(At(x, y))
    }
}

/// Work generic over a threshold function, see [`Map::with`].
pub(crate) trait MapRun<R> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> R;
}

/// A [`Map`] or a [`Mask`], whichever a method holds.
pub(crate) trait Thresholds {
    fn with<R>(&self, run: impl MapRun<R>) -> R;
}

impl Thresholds for Map {
    fn with<R>(&self, run: impl MapRun<R>) -> R {
        Map::with(self, run)
    }
}

impl Thresholds for Mask {
    fn with<R>(&self, run: impl MapRun<R>) -> R {
        Mask::with(self, run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_4_is_the_classic_matrix() {
        let expected = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
        let matrix = Matrix::bayer(2);
        let thresholds: Vec<u16> = expected.iter().map(|&r| threshold(r, 16)).collect();
        assert_eq!(matrix.thresholds(), thresholds);
        assert_eq!(matrix.at(5, 4), matrix.at(1, 0));
    }

    #[test]
    fn thresholds_are_centred() {
        assert_eq!(threshold(0, 4), 8192);
        assert_eq!(threshold(3, 4), 57344);
        assert_eq!(threshold(0, 1), 32768);
    }

    #[test]
    fn clustered_grows_from_the_corners() {
        let matrix = Matrix::clustered(8, Spot::Round);
        assert!(matrix.at(0, 0) < matrix.at(3, 3));
        assert_eq!(
            matrix.thresholds().iter().max(),
            Some(&matrix.at(3, 3).max(matrix.at(4, 4)))
        );
    }

    #[test]
    fn r2_matches_roberts_formula() {
        for (x, y) in [(0, 0), (1, 0), (0, 1), (17, 5), (1000, 333)] {
            let z = (0.754_877_666_246_692_7 * f64::from(x) + 0.569_840_290_998_053_2 * f64::from(y)).fract();
            let t = if z < 0.5 { 2.0 * z } else { 2.0 - 2.0 * z };
            let ours = f64::from(r2(x, y, 0)) / 65536.0;
            assert!((ours - t).abs() < 1e-4, "{x},{y}: {ours} vs {t}");
        }
    }

    #[test]
    fn tpdf_is_triangular() {
        let mut bins = [0u32; 4];
        for i in 0..40_000 {
            bins[usize::from(tpdf(3, i % 200, i / 200, 0) >> 14)] += 1;
        }
        // A triangle on 0..1 puts 1/8, 3/8, 3/8, 1/8 in the quarters.
        for (bin, expected) in bins.iter().zip([5000, 15000, 15000, 5000]) {
            assert!(bin.abs_diff(expected) < 600, "{bins:?}");
        }
    }

    #[test]
    fn line_screen_repeats_across_the_lines() {
        let screen = LineScreen::new(6.0, 0.0);
        // Horizontal lines: constant along x, period 6 down y.
        assert_eq!(screen.at(0, 2), screen.at(9, 2));
        assert_eq!(screen.at(3, 1), screen.at(3, 7));
        assert_eq!(screen.at(0, 0), u16::MAX);
        assert!(screen.at(0, 3) < 600);
        let diagonal = LineScreen::new(4.0, 45.0);
        assert_eq!(diagonal.at(5, 5), diagonal.at(6, 6));
    }

    #[test]
    fn spatiotemporal_thresholds_follow_the_golden_ratio() {
        let matrix = Arc::new(Matrix::bayer(2));
        let at = |frame| Mask::spatiotemporal(matrix.clone(), frame).at(1, 2);
        // Over 16 frames a pixel's thresholds leave no gap wider than the three-distance bound.
        let mut seen: Vec<u16> = (0..16).map(at).collect();
        seen.sort_unstable();
        let widest = seen
            .windows(2)
            .map(|w| w[1] - w[0])
            .chain([seen[0].wrapping_sub(seen[15])])
            .max()
            .unwrap();
        assert!(u32::from(widest) < 65536 / 16 * 2, "{seen:?}");
    }

    #[test]
    fn ign_stays_in_range_and_varies() {
        let values: Vec<u16> = (0..64).map(|x| ign(x, 7, 0)).collect();
        assert!(values.windows(2).any(|w| w[0] != w[1]));
        assert_ne!(ign(3, 3, 0), ign(3, 3, 1));
    }
}
