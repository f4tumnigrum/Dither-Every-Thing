//! Adjustments driven by statistics: automatic levels, histogram equalization, CLAHE and Otsu's
//! threshold. Statistics come from a proxy whose long side is [`PROXY_SIDE`], so a preview and an
//! export of the same picture measure the same thing (design §7.3); the maps they produce are then
//! applied to every pixel at full size.

use std::borrow::Cow;

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Image, Plane};
use dither_color::luminance;
use dither_color::transfer::linear_to_srgb_fast;

use crate::adjust::percentiles;
use crate::encoding::{Encoding, Lut1};
use crate::pixel::{map_luminance, map_samples, rgb_planes, with_color};
use crate::point::Levels;

/// The long side of the proxy statistics are measured on.
pub const PROXY_SIDE: u32 = 512;

/// The proxy size for an image of `width × height`: the same if its long side is at most
/// [`PROXY_SIDE`], else scaled so it is, each side at least 1.
pub fn proxy_size(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= PROXY_SIDE {
        return (width, height);
    }
    let scale = f64::from(PROXY_SIDE) / f64::from(long);
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).clamp(1, PROXY_SIDE);
    (side(width), side(height))
}

/// Source samples and weights for each output sample along one axis, averaging the source area
/// each output sample covers.
fn area_weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (lo, hi) = (i as f64 * scale, (i + 1) as f64 * scale);
            let first = lo.floor() as usize;
            let last = (hi.ceil() as usize).min(from);
            let w = (first..last)
                .map(|j| ((hi.min((j + 1) as f64) - lo.max(j as f64)) / scale) as f32)
                .collect();
            (first, w)
        })
        .collect()
}

/// Shrinks a plane by area averaging, which is how a smaller photo of the same scene would see it.
fn shrink(plane: &Plane<f32>, width: u32, height: u32) -> Plane<f32> {
    let across = area_weights(plane.width() as usize, width as usize);
    let down = area_weights(plane.height() as usize, height as usize);
    let mut wide = Plane::new(width, plane.height(), 0.0f32);
    let _ = try_for_each_band(wide.as_mut_slice(), width as usize, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(width as usize).enumerate() {
            let src = plane.row((first + i) as u32);
            for (out, (start, taps)) in row.iter_mut().zip(&across) {
                *out = src[*start..][..taps.len()].iter().zip(taps).map(|(v, w)| v * w).sum();
            }
        }
        Ok::<(), ()>(())
    });
    let mut out = Plane::new(width, height, 0.0f32);
    let _ = try_for_each_band(out.as_mut_slice(), width as usize, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(width as usize).enumerate() {
            let (start, taps) = &down[first + i];
            for (k, &w) in taps.iter().enumerate() {
                for (out, v) in row.iter_mut().zip(wide.row((start + k) as u32)) {
                    *out += v * w;
                }
            }
        }
        Ok::<(), ()>(())
    });
    out
}

/// `plane` at [`proxy_size`], area-averaged; borrowed when it is small enough already.
pub fn proxy(plane: &Plane<f32>) -> Cow<'_, Plane<f32>> {
    let (w, h) = proxy_size(plane.width(), plane.height());
    if (w, h) == (plane.width(), plane.height()) {
        Cow::Borrowed(plane)
    } else {
        Cow::Owned(shrink(plane, w, h))
    }
}

/// The tone statistics are measured on: luminance, area-averaged in linear light at proxy size,
/// then encoded and clamped to `0..=1`.
pub fn tone_proxy(image: &Image, encoding: Encoding) -> Plane<f32> {
    let lum = match image.color_planes() {
        [gray] => Cow::Borrowed(gray),
        _ => {
            let [r, g, b] = rgb_planes(image);
            let data = r
                .as_slice()
                .iter()
                .zip(g.as_slice())
                .zip(b.as_slice())
                .map(|((r, g), b)| luminance([*r, *g, *b]))
                .collect();
            Cow::Owned(Plane::from_vec(r.width(), r.height(), data).expect("same size"))
        }
    };
    proxy(&lum).map(|v| encoding.encode(v).clamp(0.0, 1.0))
}

/// Each colour plane at proxy size, encoded and clamped to `0..=1`.
pub fn channel_proxies(image: &Image, encoding: Encoding) -> Vec<Plane<f32>> {
    image
        .color_planes()
        .iter()
        .map(|p| proxy(p).map(|v| encoding.encode(v).clamp(0.0, 1.0)))
        .collect()
}

/// Counts of samples in `0..=1` in equal bins; bin `i` holds `i/n ≤ v < (i+1)/n`, and 1 falls in
/// the last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    counts: Vec<u64>,
}

impl Histogram {
    /// # Panics
    /// If `bins` is 0.
    pub fn new(bins: usize) -> Self {
        assert!(bins > 0, "a histogram needs a bin");
        Self { counts: vec![0; bins] }
    }

    pub fn of(samples: &[f32], bins: usize) -> Self {
        let mut h = Self::new(bins);
        for &v in samples {
            h.add(v);
        }
        h
    }

    #[inline]
    pub fn bin(&self, v: f32) -> usize {
        let n = self.counts.len();
        ((v.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1)
    }

    #[inline]
    pub fn add(&mut self, v: f32) {
        let i = self.bin(v);
        self.counts[i] += 1;
    }

    pub fn counts(&self) -> &[u64] {
        &self.counts
    }

    pub fn total(&self) -> u64 {
        self.counts.iter().sum()
    }

    /// The fraction of samples below each bin edge: `bins + 1` values from 0 to 1. Reading it
    /// with linear interpolation is the equalizing map, treating samples as spread evenly within
    /// their bins. Empty histograms give the identity.
    pub fn cdf_edges(&self) -> Vec<f32> {
        edges(&self.counts)
    }
}

fn edges<T: Copy + Into<u64>>(counts: &[T]) -> Vec<f32> {
    let total: u64 = counts.iter().map(|&c| c.into()).sum();
    let n = counts.len();
    if total == 0 {
        return (0..=n).map(|i| i as f32 / n as f32).collect();
    }
    let mut out = Vec::with_capacity(n + 1);
    out.push(0.0);
    let mut seen = 0u64;
    for &c in counts {
        seen += c.into();
        out.push((seen as f64 / total as f64) as f32);
    }
    out
}

/// A map from [`Histogram::cdf_edges`] read at `v`.
#[inline]
fn read_edges(edges: &[f32], v: f32) -> f32 {
    let n = edges.len() - 1;
    let x = v.clamp(0.0, 1.0) * n as f32;
    let i = (x as usize).min(n - 1);
    let t = x - i as f32;
    edges[i] + (edges[i + 1] - edges[i]) * t
}

/// Otsu's threshold (Otsu 1979) for a histogram over `0..=1`: the bin edge that splits the
/// samples into two classes with the greatest between-class variance. Where several edges tie
/// (an empty gap between two modes), the middle one. Returned as a value in `0..=1`; samples at or
/// above it are the light class. An empty histogram gives 0.5.
pub fn otsu(counts: &[u64]) -> f32 {
    let n = counts.len();
    let total: u64 = counts.iter().sum();
    if n < 2 || total == 0 {
        return 0.5;
    }
    let sum: f64 = counts.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let (mut weight, mut first_sum) = (0u64, 0f64);
    let (mut best, mut first, mut last) = (-1f64, 0usize, 0usize);
    // Splitting before bin `k`: class 0 is bins `0..k`.
    for k in 1..n {
        weight += counts[k - 1];
        first_sum += (k - 1) as f64 * counts[k - 1] as f64;
        if weight == 0 || weight == total {
            continue;
        }
        let (w0, w1) = (weight as f64, (total - weight) as f64);
        let (m0, m1) = (first_sum / w0, (sum - first_sum) / w1);
        let between = w0 * w1 * (m0 - m1) * (m0 - m1);
        if between > best {
            (best, first, last) = (between, k, k);
        } else if between >= best {
            last = k;
        }
    }
    if best < 0.0 {
        return 0.5;
    }
    ((first + last) as f32 / 2.0) / n as f32
}

/// [`otsu`] of samples in `0..=1`, from a 256-bin histogram.
pub fn otsu_samples(samples: &[f32]) -> f32 {
    otsu(Histogram::of(samples, 256).counts())
}

/// [`otsu`] of an image's luminance, measured encoded (`encoding`) on the proxy; the threshold is
/// in the same encoding.
pub fn otsu_threshold(image: &Image, encoding: Encoding) -> f32 {
    otsu_samples(tone_proxy(image, encoding).as_slice())
}

/// Automatic levels: black and white points where `clip_black` and `clip_white` of the samples
/// clip, from the proxy's sRGB-encoded histogram, applied as [`Levels`]. Linked, all channels share
/// one pair from their combined histogram (keeping colour balance, Photoshop's "monochromatic
/// contrast"); per channel, each stretches on its own, which also removes colour casts. With
/// `midtones`, a gamma then brings the mean tone to the middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoLevels {
    /// Fractions, `0..=0.5`.
    pub clip_black: f32,
    pub clip_white: f32,
    pub per_channel: bool,
    pub midtones: bool,
}

impl Default for AutoLevels {
    fn default() -> Self {
        Self {
            clip_black: 0.005,
            clip_white: 0.005,
            per_channel: false,
            midtones: false,
        }
    }
}

impl AutoLevels {
    /// The levels for each colour plane of `image`, from its proxy.
    pub fn levels(&self, image: &Image) -> Vec<Levels> {
        let proxies = channel_proxies(image, Encoding::Srgb);
        let fit = |sets: &[&[f32]]| {
            let (black, white) = percentiles(sets, self.clip_black, self.clip_white);
            let mut levels = if white - black > 1.0 / 255.0 {
                Levels::stretch(black, white)
            } else {
                Levels::IDENTITY
            };
            if self.midtones {
                let n: usize = sets.iter().map(|s| s.len()).sum();
                let mean = sets
                    .iter()
                    .flat_map(|s| s.iter())
                    .map(|&v| f64::from(levels.map(v)))
                    .sum::<f64>()
                    / n.max(1) as f64;
                if (0.02..0.98).contains(&mean) {
                    levels.gamma = (libm::log(mean) / libm::log(0.5)).clamp(0.1, 10.0) as f32;
                }
            }
            levels
        };
        if self.per_channel {
            proxies.iter().map(|p| fit(&[p.as_slice()])).collect()
        } else {
            let sets: Vec<&[f32]> = proxies.iter().map(Plane::as_slice).collect();
            vec![fit(&sets); proxies.len()]
        }
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let luts: Vec<Lut1> = self
            .levels(image)
            .iter()
            .map(|l| Lut1::new(Encoding::Srgb, |v| l.map(v)))
            .collect();
        map_samples(image, false, cancel, |c, v| luts[c].apply(v))
    }
}

/// What a histogram adjustment changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EqualizeMode {
    /// The sRGB-encoded luminance, scaling colours to match in linear light: contrast without
    /// shifting colour.
    #[default]
    Luminance,
    /// Each channel on its own, which shifts colour as it balances.
    Channels,
}

impl EqualizeMode {
    pub const ALL: [EqualizeMode; 2] = [EqualizeMode::Luminance, EqualizeMode::Channels];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Luminance => "luminance",
            Self::Channels => "channels",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

const EQUALIZE_BINS: usize = 1024;

/// Global histogram equalization: each sRGB-encoded tone moves to its rank (the fraction of the
/// proxy's samples below it), which spreads the tones evenly over `0..=1`. `amount` mixes the
/// map with the identity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Equalize {
    pub mode: EqualizeMode,
    /// `0..=1`.
    pub amount: f32,
}

impl Default for Equalize {
    fn default() -> Self {
        Self {
            mode: EqualizeMode::Luminance,
            amount: 1.0,
        }
    }
}

impl Equalize {
    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let amount = self.amount.clamp(0.0, 1.0);
        let lut = |samples: &[f32]| {
            let edges = Histogram::of(samples, EQUALIZE_BINS).cdf_edges();
            Lut1::new(Encoding::Srgb, |v| v + (read_edges(&edges, v) - v) * amount)
        };
        match self.mode {
            EqualizeMode::Luminance => {
                let lut = lut(tone_proxy(image, Encoding::Srgb).as_slice());
                map_luminance(image, cancel, |_, _, y| lut.apply(y))
            }
            EqualizeMode::Channels => {
                let luts: Vec<Lut1> = channel_proxies(image, Encoding::Srgb)
                    .iter()
                    .map(|p| lut(p.as_slice()))
                    .collect();
                map_samples(image, false, cancel, |c, v| luts[c].apply(v))
            }
        }
    }
}

const CLAHE_BINS: usize = 256;

/// Contrast-limited adaptive histogram equalization (Zuiderveld 1994). The proxy is split into a
/// grid of tiles; each tile's 256-bin histogram is clipped at `clip_limit` times its mean bin
/// height, the excess spread over all bins, and its cumulative sum becomes that tile's tone map.
/// Every pixel then blends the maps of the four nearest tile centres bilinearly (two at the edges,
/// one in the corners), so tiles never show. The clip limit bounds how much contrast any map adds:
/// 1 changes nothing, large values approach plain adaptive equalization and amplify noise.
///
/// The tile grid is laid over the picture in relative coordinates, so the maps from the proxy
/// apply to the image at any size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clahe {
    /// Tiles across and down, each at least 1.
    pub tiles: [u32; 2],
    /// In multiples of the mean bin height, at least 1.
    pub clip_limit: f32,
    pub mode: EqualizeMode,
    /// `0..=1`, mixing the maps with the identity.
    pub amount: f32,
}

impl Default for Clahe {
    fn default() -> Self {
        Self {
            tiles: [8, 8],
            clip_limit: 3.0,
            mode: EqualizeMode::Luminance,
            amount: 1.0,
        }
    }
}

/// Clips `counts` at `limit` and spreads the excess as Zuiderveld does: evenly first, then what
/// is left one by one in strides across the bins below the limit.
fn clip_histogram(counts: &mut [u32], limit: u32) {
    let excess: u64 = counts.iter().map(|&c| u64::from(c.saturating_sub(limit))).sum();
    if excess == 0 {
        return;
    }
    let bins = counts.len() as u64;
    let step = (excess / bins) as u32;
    let upper = limit.saturating_sub(step);
    let mut left = excess;
    for c in counts.iter_mut() {
        if *c > limit {
            *c = limit;
        } else if *c > upper {
            left -= u64::from(limit - *c);
            *c = limit;
        } else {
            *c += step;
            left -= u64::from(step);
        }
    }
    while left > 0 {
        let before = left;
        let stride = (bins / left).max(1) as usize;
        let mut i = 0;
        while i < counts.len() && left > 0 {
            if counts[i] < limit {
                counts[i] += 1;
                left -= 1;
            }
            i += stride;
        }
        if left == before {
            break;
        }
    }
}

/// The tone maps of a [`Clahe`] grid, ready to apply at any size.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaheMaps {
    tiles: [usize; 2],
    /// Per tile, row by row, `CLAHE_BINS + 1` edge values.
    maps: Vec<f32>,
}

impl ClaheMaps {
    fn map(&self, tx: usize, ty: usize) -> &[f32] {
        let len = CLAHE_BINS + 1;
        &self.maps[(ty * self.tiles[0] + tx) * len..][..len]
    }

    /// Where a pixel at `(x, y)` of a `width × height` image falls among the tile centres: the
    /// tile before it and the fraction towards the next, per axis.
    #[inline]
    fn locate(&self, x: u32, y: u32, width: u32, height: u32) -> [(usize, usize, f32); 2] {
        let axis = |i: u32, size: u32, tiles: usize| {
            let g = ((f64::from(i) + 0.5) / f64::from(size) * tiles as f64 - 0.5).clamp(0.0, (tiles - 1) as f64);
            let i0 = g.floor() as usize;
            (i0, (i0 + 1).min(tiles - 1), (g - i0 as f64) as f32)
        };
        [axis(x, width, self.tiles[0]), axis(y, height, self.tiles[1])]
    }

    /// The tone `v` (`0..=1`) maps to at pixel `(x, y)` of a `width × height` image.
    pub fn at(&self, x: u32, y: u32, width: u32, height: u32, v: f32) -> f32 {
        let [(x0, x1, fx), (y0, y1, fy)] = self.locate(x, y, width, height);
        let read = |tx, ty| read_edges(self.map(tx, ty), v);
        let top = read(x0, y0) + (read(x1, y0) - read(x0, y0)) * fx;
        let bottom = read(x0, y1) + (read(x1, y1) - read(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
}

impl Clahe {
    /// The tile maps for tones in `proxy` (values in `0..=1`).
    pub fn maps(&self, proxy: &Plane<f32>) -> ClaheMaps {
        let (pw, ph) = (proxy.width() as usize, proxy.height() as usize);
        // An empty proxy gives one tile with an empty histogram, whose map is the identity.
        let tiles = [
            (self.tiles[0] as usize).min(pw).max(1),
            (self.tiles[1] as usize).min(ph).max(1),
        ];
        let bounds = |i: usize, n: usize, size: usize| (i * size / n, (i + 1) * size / n);
        let mut maps = Vec::with_capacity(tiles[0] * tiles[1] * (CLAHE_BINS + 1));
        for ty in 0..tiles[1] {
            let (y0, y1) = bounds(ty, tiles[1], ph);
            for tx in 0..tiles[0] {
                let (x0, x1) = bounds(tx, tiles[0], pw);
                let mut counts = [0u32; CLAHE_BINS];
                for y in y0..y1 {
                    for &v in &proxy.row(y as u32)[x0..x1] {
                        counts[((v.clamp(0.0, 1.0) * CLAHE_BINS as f32) as usize).min(CLAHE_BINS - 1)] += 1;
                    }
                }
                let area = ((x1 - x0) * (y1 - y0)) as f64;
                let limit = (f64::from(self.clip_limit.max(1.0)) * area / CLAHE_BINS as f64)
                    .round()
                    .max(1.0) as u32;
                clip_histogram(&mut counts, limit);
                let edges = edges(&counts);
                let amount = self.amount.clamp(0.0, 1.0);
                maps.extend(edges.iter().enumerate().map(|(i, &e)| {
                    let v = i as f32 / CLAHE_BINS as f32;
                    v + (e - v) * amount
                }));
            }
        }
        ClaheMaps { tiles, maps }
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let (w, h) = (image.width(), image.height());
        let decode = Lut1::new(Encoding::Srgb, |e| e);
        match self.mode {
            EqualizeMode::Luminance => {
                let maps = self.maps(&tone_proxy(image, Encoding::Srgb));
                cancel.check()?;
                map_luminance(image, cancel, |x, y, lum| {
                    decode.at(maps.at(x, y, w, h, linear_to_srgb_fast(lum.clamp(0.0, 1.0))))
                })
            }
            EqualizeMode::Channels => {
                let maps: Vec<ClaheMaps> = channel_proxies(image, Encoding::Srgb)
                    .iter()
                    .map(|p| self.maps(p))
                    .collect();
                cancel.check()?;
                let mut planes = image.color_planes().to_vec();
                let width = w as usize;
                for (plane, maps) in planes.iter_mut().zip(&maps) {
                    try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS, |first, band| {
                        cancel.check()?;
                        for (i, row) in band.chunks_mut(width).enumerate() {
                            let y = (first + i) as u32;
                            for (x, v) in row.iter_mut().enumerate() {
                                let e = linear_to_srgb_fast(v.clamp(0.0, 1.0));
                                *v = decode.at(maps.at(x as u32, y, w, h, e));
                            }
                        }
                        Ok(())
                    })?;
                }
                Ok(with_color(image, planes))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer};
    use dither_color::transfer::srgb_to_linear;

    fn gray(width: u32, height: u32, f: impl FnMut(u32, u32) -> f32) -> Image {
        Image::new(Layout::Gray, Transfer::Linear, vec![Plane::from_fn(width, height, f)]).unwrap()
    }

    fn encoded(image: &Image) -> Vec<f32> {
        image.planes()[0]
            .as_slice()
            .iter()
            .map(|&v| linear_to_srgb_fast(v))
            .collect()
    }

    #[test]
    fn proxy_sizes() {
        assert_eq!(proxy_size(300, 200), (300, 200));
        assert_eq!(proxy_size(1920, 1080), (512, 288));
        assert_eq!(proxy_size(10, 4000), (1, 512));
        let plane = Plane::new(1024, 512, 0.25f32);
        let small = proxy(&plane);
        assert_eq!((small.width(), small.height()), (512, 256));
        assert!(small.as_slice().iter().all(|v| (v - 0.25).abs() < 1e-6));
    }

    #[test]
    fn otsu_lands_between_the_modes() {
        let mut samples = Vec::new();
        for i in 0..2000u32 {
            let jitter = (i % 41) as f32 / 41.0 * 0.1 - 0.05;
            samples.push(if i % 3 == 0 { 0.75 + jitter } else { 0.2 + jitter });
        }
        let t = otsu_samples(&samples);
        assert!(t > 0.25 && t < 0.7, "{t}");
        // With an empty gap, the middle of it.
        let t = otsu_samples(&[0.1, 0.1, 0.1, 0.9, 0.9, 0.9]);
        assert!((t - 0.5).abs() < 0.01, "{t}");
        assert!((otsu(&[0; 16]) - 0.5).abs() < 1e-6);
        let image = gray(64, 64, |x, _| {
            if x < 32 {
                srgb_to_linear(0.2)
            } else {
                srgb_to_linear(0.8)
            }
        });
        let t = otsu_threshold(&image, Encoding::Srgb);
        assert!(t > 0.2 && t < 0.8, "{t}");
    }

    #[test]
    fn equalization_flattens_a_biased_ramp() {
        // A ramp whose tones crowd into the shadows: encoded t².
        let image = gray(400, 8, |x, _| {
            let t = x as f32 / 399.0;
            srgb_to_linear(t * t)
        });
        let before = Histogram::of(&encoded(&image), 8);
        assert!(before.counts()[0] > 3 * before.counts()[7]);
        let out = Equalize::default().apply(&image, &CancelToken::never()).unwrap();
        let after = Histogram::of(&encoded(&out), 8);
        let expected = after.total() as f64 / 8.0;
        for &c in after.counts() {
            assert!((c as f64 - expected).abs() < expected * 0.1, "{:?}", after.counts());
        }
        let none = Equalize {
            amount: 0.0,
            ..Equalize::default()
        }
        .apply(&image, &CancelToken::never())
        .unwrap();
        for (a, b) in none.planes()[0].as_slice().iter().zip(image.planes()[0].as_slice()) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn auto_levels_stretches_to_the_ends() {
        let image = gray(200, 4, |x, _| srgb_to_linear(0.3 + 0.4 * x as f32 / 199.0));
        let auto = AutoLevels {
            clip_black: 0.0,
            clip_white: 0.0,
            ..AutoLevels::default()
        };
        let out = auto.apply(&image, &CancelToken::never()).unwrap();
        let e = encoded(&out);
        assert!(e[0] < 0.01 && e[199] > 0.99, "{} {}", e[0], e[199]);
        let levels = AutoLevels { midtones: true, ..auto }.levels(&image);
        assert!(levels[0].gamma > 0.5 && levels[0].gamma < 2.0);
    }

    #[test]
    fn clipping_keeps_the_count() {
        let mut counts = [0u32; 16];
        counts[3] = 100;
        counts[9] = 20;
        clip_histogram(&mut counts, 12);
        assert_eq!(counts.iter().sum::<u32>(), 120);
        assert!(counts.iter().all(|&c| c <= 12));
    }

    #[test]
    fn clahe_limit_one_is_nearly_the_identity_and_more_adds_local_contrast() {
        // Two flat halves with faint texture: CLAHE should spread each half's texture.
        let image = gray(256, 128, |x, y| {
            let base = if x < 128 { 0.2 } else { 0.7 };
            srgb_to_linear(base + 0.02 * ((x * 7 + y * 3) % 5) as f32 / 5.0)
        });
        let spread = |image: &Image| {
            let e = encoded(image);
            let left: Vec<f32> = e.chunks(256).flat_map(|row| row[20..100].to_vec()).collect();
            left.iter().copied().fold(f32::MIN, f32::max) - left.iter().copied().fold(f32::MAX, f32::min)
        };
        let flat = Clahe {
            clip_limit: 1.0,
            ..Clahe::default()
        }
        .apply(&image, &CancelToken::never())
        .unwrap();
        for (a, b) in encoded(&flat).iter().zip(encoded(&image)) {
            assert!((a - b).abs() < 0.02, "{a} {b}");
        }
        let strong = Clahe {
            clip_limit: 8.0,
            ..Clahe::default()
        }
        .apply(&image, &CancelToken::never())
        .unwrap();
        assert!(
            spread(&strong) > 2.0 * spread(&image),
            "{} {}",
            spread(&strong),
            spread(&image)
        );
    }

    #[test]
    fn empty_images_pass() {
        let empty = gray(4, 0, |_, _| 0.0);
        let cancel = CancelToken::never();
        assert_eq!(Clahe::default().apply(&empty, &cancel).unwrap(), empty);
        assert_eq!(Equalize::default().apply(&empty, &cancel).unwrap(), empty);
        assert_eq!(AutoLevels::default().apply(&empty, &cancel).unwrap(), empty);
        assert!((otsu_threshold(&empty, Encoding::Srgb) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn clahe_maps_agree_between_sizes() {
        let big = gray(1024, 512, |x, y| srgb_to_linear(((x / 8 + y / 8) % 16) as f32 / 15.0));
        let small = gray(512, 256, |x, y| srgb_to_linear(((x / 4 + y / 4) % 16) as f32 / 15.0));
        let clahe = Clahe::default();
        let a = clahe.maps(&tone_proxy(&big, Encoding::Srgb));
        let b = clahe.maps(&tone_proxy(&small, Encoding::Srgb));
        assert_eq!(a, b);
    }
}
