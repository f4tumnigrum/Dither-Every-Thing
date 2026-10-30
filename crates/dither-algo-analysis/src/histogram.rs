//! Histograms of sRGB-encoded tones, as photo editors show them.

use dither_base::{CancelToken, Image, Layout, Plane, Transfer};
use dither_color::luminance;
use dither_color::transfer::linear_to_srgb_fast;

use crate::{BAND, Error, rgb_row};

/// What a histogram counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Red,
    Green,
    Blue,
    /// Relative luminance (Rec. 709 weights), encoded with the sRGB curve.
    Luminance,
    Alpha,
}

/// Pixel counts per bin for one or more channels. Bin `i` of `n` holds the values in
/// `i / n .. (i + 1) / n` of the encoded tone; values outside `0..=1` go to the end bins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    pub channels: Vec<Channel>,
    /// `bins[c][i]`: the count of bin `i` for `channels[c]`.
    pub bins: Vec<Vec<u64>>,
    pub pixels: u64,
}

impl Histogram {
    pub fn bin_count(&self) -> usize {
        self.bins.first().map_or(0, Vec::len)
    }

    /// The counts of one channel, if it was counted.
    pub fn of(&self, channel: Channel) -> Option<&[u64]> {
        let i = self.channels.iter().position(|&c| c == channel)?;
        Some(&self.bins[i])
    }
}

#[inline]
fn bin(v: f32, n: usize) -> usize {
    let t = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    ((t * n as f32) as usize).min(n - 1)
}

/// Counts the pixels of `image` into `bins` bins (1 to 4096) for each of `channels`. Color
/// channels are sRGB-encoded first, so bins are spaced as code values are; alpha is counted as is.
/// An image without alpha counts every pixel as opaque.
pub fn histogram(image: &Image, channels: &[Channel], bins: usize, cancel: &CancelToken) -> Result<Histogram, Error> {
    if !(1..=4096).contains(&bins) {
        return Err(Error::Invalid(format!("{bins} bins; use 1 to 4096")));
    }
    let (w, h) = (image.width(), image.height());
    let mut counts = vec![vec![0u64; bins]; channels.len()];
    for y in 0..h {
        if (y as usize).is_multiple_of(BAND) {
            cancel.check()?;
        }
        let [r, g, b] = rgb_row(image, y);
        let alpha = image.alpha().map(|a| a.row(y));
        for x in 0..w as usize {
            for (c, channel) in channels.iter().enumerate() {
                let v = match channel {
                    Channel::Red => linear_to_srgb_fast(r[x]),
                    Channel::Green => linear_to_srgb_fast(g[x]),
                    Channel::Blue => linear_to_srgb_fast(b[x]),
                    Channel::Luminance => linear_to_srgb_fast(luminance([r[x], g[x], b[x]])),
                    Channel::Alpha => alpha.map_or(1.0, |a| a[x]),
                };
                counts[c][bin(v, bins)] += 1;
            }
        }
    }
    Ok(Histogram {
        channels: channels.to_vec(),
        bins: counts,
        pixels: u64::from(w) * u64::from(h),
    })
}

/// A picture of `hist`, `width × height`: one filled curve per channel drawn on black, red, green
/// and blue in their own colors (adding where they overlap) and luminance and alpha in white.
/// `log` scales counts logarithmically, which shows small populations next to big ones.
pub fn histogram_image(hist: &Histogram, width: u32, height: u32, log: bool) -> Image {
    let (w, h) = (width.max(1), height.max(1));
    let mut planes = [0, 1, 2].map(|_| Plane::new(w, h, 0.0f32));
    let n = hist.bin_count().max(1);
    let scale = |v: u64| {
        if log { libm::log1p(v as f64) } else { v as f64 }
    };
    let top = hist
        .bins
        .iter()
        .flat_map(|b| b.iter().copied())
        .map(scale)
        .fold(0.0f64, f64::max);
    for (channel, counts) in hist.channels.iter().zip(&hist.bins) {
        let tint: [f32; 3] = match channel {
            Channel::Red => [1.0, 0.0, 0.0],
            Channel::Green => [0.0, 1.0, 0.0],
            Channel::Blue => [0.0, 0.0, 1.0],
            Channel::Luminance | Channel::Alpha => [0.6, 0.6, 0.6],
        };
        for x in 0..w {
            let i = (x as usize * n / w as usize).min(n - 1);
            let level = if top > 0.0 { scale(counts[i]) / top } else { 0.0 };
            let filled = (level * f64::from(h)).round() as u32;
            for y in h - filled.min(h)..h {
                for (plane, t) in planes.iter_mut().zip(tint) {
                    let v = plane.get(x, y);
                    plane.set(x, y, (v + t).min(1.0));
                }
            }
        }
    }
    Image::new(Layout::Rgb, Transfer::Linear, planes.into()).expect("three planes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_sum_to_the_pixels() {
        let plane = Plane::from_fn(37, 11, |x, y| (x * y) as f32 / 400.0);
        let image = Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap();
        let channels = [Channel::Luminance, Channel::Red, Channel::Alpha];
        let hist = histogram(&image, &channels, 64, &CancelToken::never()).unwrap();
        for counts in &hist.bins {
            assert_eq!(counts.iter().sum::<u64>(), 37 * 11);
        }
        assert_eq!(hist.of(Channel::Alpha).unwrap()[63], 37 * 11);
        assert!(hist.of(Channel::Blue).is_none());
        let picture = histogram_image(&hist, 128, 50, true);
        assert_eq!((picture.width(), picture.height()), (128, 50));
        assert!(histogram(&image, &channels, 0, &CancelToken::never()).is_err());
    }

    #[test]
    fn bins_follow_code_values() {
        // A linear value that encodes to sRGB 0.75 lands in the last of four bins.
        let v = dither_color::transfer::srgb_to_linear(0.75);
        let plane = Plane::from_vec(2, 1, vec![0.0, v]).unwrap();
        let image = Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap();
        let hist = histogram(&image, &[Channel::Luminance], 4, &CancelToken::never()).unwrap();
        assert_eq!(hist.bins[0], [1, 0, 0, 1]);
    }
}
