//! Palettes made from the colors of an image.

pub(crate) mod kmeans;
mod median_cut;
mod neuquant;
mod octree;
mod wu;

use dither_base::CancelToken;
use dither_color::{MAX_COLORS, Palette, Rgb8, linear_to_oklab};

use crate::{Error, Histogram};

/// How colors are chosen from an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Method {
    /// Median cut (Heckbert, 1982): split the box of colors with the widest range at its median
    /// until there are enough boxes, then take each box's mean.
    MedianCut,
    /// Wu's greedy orthogonal bipartition (Xiaolin Wu, "Efficient Statistical Computations for
    /// Optimal Color Quantization", Graphics Gems II, 1991): split the box that most reduces the
    /// summed squared error, on a 32-level histogram.
    #[default]
    Wu,
    /// An octree (Gervautz and Purgathofer, 1988), merging the least used branches until the
    /// palette fits.
    Octree,
    /// k-means in OKLab, started by k-means++ (Arthur and Vassilvitskii, 2007). Locked colors stay
    /// fixed centres, so the free colors settle around them.
    KMeans,
    /// NeuQuant (Anthony Dekker, "Kohonen neural networks for optimal colour quantization",
    /// Network: Computation in Neural Systems, 1994): a one-dimensional self-organising map trained
    /// on a fixed sample of the pixels.
    NeuQuant,
}

impl Method {
    pub const ALL: [Method; 5] = [
        Method::MedianCut,
        Method::Wu,
        Method::Octree,
        Method::KMeans,
        Method::NeuQuant,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::MedianCut => "median-cut",
            Self::Wu => "wu",
            Self::Octree => "octree",
            Self::KMeans => "kmeans",
            Self::NeuQuant => "neuquant",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MedianCut => "Median cut",
            Self::Wu => "Wu",
            Self::Octree => "Octree",
            Self::KMeans => "k-means (OKLab)",
            Self::NeuQuant => "NeuQuant",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// What to make: how many colors, which must be in the palette, and the seed for k-means++.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub count: usize,
    pub locked: Vec<Rgb8>,
    pub seed: u64,
    /// NeuQuant's sampling factor: 1 learns from every pixel, 30 from one in 30 (faster, coarser).
    pub sample_factor: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            count: 16,
            locked: Vec::new(),
            seed: 0,
            sample_factor: 10,
        }
    }
}

/// A palette of `settings.count` colors for `pixels` (8-bit sRGB, in raster order).
///
/// The locked colors come first, in the order given, then the rest from dark to light. An image
/// with no more distinct colors than asked for gets exactly its own colors, so the result can be
/// shorter than `count`; [`Method::Wu`] can also stop short when the image has fewer distinct
/// colors at 5 bits per channel. Other methods than [`Method::KMeans`] make `count` colors and then
/// give up, for each locked color, the one closest to it.
pub fn generate(pixels: &[Rgb8], method: Method, settings: &Settings, cancel: &CancelToken) -> Result<Palette, Error> {
    let count = settings.count;
    if !(1..=MAX_COLORS).contains(&count) {
        return Err(Error::Count(count));
    }
    let locked = dedupe_exact(&settings.locked);
    if locked.len() > count {
        return Err(Error::TooManyLocked {
            locked: locked.len(),
            count,
        });
    }
    if pixels.is_empty() {
        return if locked.is_empty() {
            Err(Error::NoPixels)
        } else {
            Ok(Palette::new(locked)?)
        };
    }
    let histogram = Histogram::new(pixels);
    let own: Vec<Rgb8> = histogram
        .colors
        .iter()
        .copied()
        .filter(|c| !locked.contains(c))
        .collect();
    if locked.len() + own.len() <= count {
        return finish(locked, own);
    }
    let free = count - locked.len();
    if free == 0 {
        return finish(locked, Vec::new());
    }
    let colors = match method {
        Method::KMeans => kmeans::kmeans(&histogram, free, &locked, settings.seed, cancel)?,
        other => {
            cancel.check()?;
            let made = match other {
                Method::MedianCut => median_cut::median_cut(&histogram, count),
                Method::Wu => wu::wu(&histogram, count),
                Method::Octree => octree::octree(&histogram, count),
                _ => neuquant::neuquant(pixels, count, settings.sample_factor, cancel)?,
            };
            give_up_nearest(made, &locked)
        }
    };
    finish(locked, colors)
}

/// The colors without exact repeats, first occurrences kept.
fn dedupe_exact(colors: &[Rgb8]) -> Vec<Rgb8> {
    let mut out: Vec<Rgb8> = Vec::with_capacity(colors.len());
    for &c in colors {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// The OKLab lightness, for ordering.
pub(crate) fn lightness(c: Rgb8) -> f32 {
    linear_to_oklab(c.linear())[0]
}

/// `locked`, then `rest` from dark to light.
fn finish(locked: Vec<Rgb8>, mut rest: Vec<Rgb8>) -> Result<Palette, Error> {
    rest.sort_by(|a, b| lightness(*a).total_cmp(&lightness(*b)).then(a.cmp(b)));
    let mut colors = locked;
    colors.extend(rest);
    Ok(Palette::new(colors)?)
}

/// `made` without, for each locked color in turn, the made color closest to it in OKLab.
fn give_up_nearest(mut made: Vec<Rgb8>, locked: &[Rgb8]) -> Vec<Rgb8> {
    for &l in locked {
        if made.is_empty() {
            break;
        }
        let target = linear_to_oklab(l.linear());
        let mut best = (0, f32::INFINITY);
        for (i, c) in made.iter().enumerate() {
            let p = linear_to_oklab(c.linear());
            let d = (0..3).map(|k| (p[k] - target[k]) * (p[k] - target[k])).sum::<f32>();
            if d < best.1 {
                best = (i, d);
            }
        }
        made.remove(best.0);
    }
    made
}

/// The weighted mean of 8-bit colors, rounded.
pub(crate) fn mean(colors: impl Iterator<Item = (Rgb8, u64)>) -> Option<Rgb8> {
    let (mut sum, mut weight) = ([0u64; 3], 0u64);
    for (c, w) in colors {
        sum[0] += u64::from(c.r) * w;
        sum[1] += u64::from(c.g) * w;
        sum[2] += u64::from(c.b) * w;
        weight += w;
    }
    (weight > 0).then(|| {
        let channel = |s: u64| ((s + weight / 2) / weight) as u8;
        Rgb8::new(channel(sum[0]), channel(sum[1]), channel(sum[2]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two flat halves, dark red and light blue, with a little texture.
    fn two_clusters() -> (Vec<Rgb8>, [Rgb8; 2]) {
        let mut px = Vec::new();
        for i in 0..400u32 {
            let wobble = (i % 5) as u8;
            px.push(Rgb8::new(118 + wobble, 20, 30));
            px.push(Rgb8::new(40, 120, 200 + wobble));
        }
        (px, [Rgb8::new(120, 20, 30), Rgb8::new(40, 120, 202)])
    }

    #[test]
    fn two_clusters_give_their_two_means() {
        let (px, means) = two_clusters();
        for method in Method::ALL {
            let settings = Settings {
                count: 2,
                ..Settings::default()
            };
            let palette = generate(&px, method, &settings, &CancelToken::never()).unwrap();
            assert_eq!(palette.len(), 2, "{method:?}");
            // Dark first.
            for (got, want) in palette.colors().iter().zip(means) {
                let off = [got.r.abs_diff(want.r), got.g.abs_diff(want.g), got.b.abs_diff(want.b)];
                // NeuQuant learns towards the means without reaching them exactly; Wu works on
                // 5-bit bins but averages the 8-bit values.
                let tolerance = if method == Method::NeuQuant { 6 } else { 1 };
                assert!(off.iter().all(|&d| d <= tolerance), "{method:?}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn few_colors_come_back_as_they_are() {
        let px = [0x101010, 0xff0000, 0x101010, 0xffffff].map(Rgb8::from_u32);
        for method in Method::ALL {
            let settings = Settings {
                count: 8,
                locked: vec![Rgb8::from_u32(0x00ff00)],
                ..Settings::default()
            };
            let palette = generate(&px, method, &settings, &CancelToken::never()).unwrap();
            let hex: Vec<String> = palette.colors().iter().map(ToString::to_string).collect();
            assert_eq!(hex, ["#00ff00", "#101010", "#ff0000", "#ffffff"], "{method:?}");
        }
    }

    #[test]
    fn errors() {
        let px = [Rgb8::BLACK];
        let never = CancelToken::never();
        let count = |n| Settings {
            count: n,
            ..Settings::default()
        };
        assert_eq!(generate(&px, Method::Wu, &count(0), &never), Err(Error::Count(0)));
        assert_eq!(generate(&px, Method::Wu, &count(257), &never), Err(Error::Count(257)));
        assert_eq!(generate(&[], Method::Wu, &count(4), &never), Err(Error::NoPixels));
        let locked = Settings {
            count: 1,
            locked: vec![Rgb8::BLACK, Rgb8::WHITE],
            ..Settings::default()
        };
        assert!(matches!(
            generate(&px, Method::Wu, &locked, &never),
            Err(Error::TooManyLocked { locked: 2, count: 1 })
        ));
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let many: Vec<Rgb8> = (0..1000u32).map(|i| Rgb8::from_u32(i * 4099)).collect();
        assert!(matches!(
            generate(&many, Method::KMeans, &count(8), &cancelled),
            Err(Error::Cancelled(_))
        ));
    }

    #[test]
    fn names_round_trip() {
        for m in Method::ALL {
            assert_eq!(Method::from_name(m.name()), Some(m));
        }
    }
}
