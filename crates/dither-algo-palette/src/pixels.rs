//! Pixels as 8-bit colors, and their histogram: what the generation methods count.

use dither_base::Plane;
use dither_color::Rgb8;

/// The pixels of linear-light color planes (one gray plane or three) as 8-bit sRGB in raster
/// order, leaving out pixels whose alpha is under one half.
///
/// # Panics
/// If the planes differ in size or there are not one or three.
pub fn pixels(planes: &[Plane<f32>], alpha: Option<&Plane<f32>>) -> Vec<Rgb8> {
    assert!(matches!(planes.len(), 1 | 3), "{} color planes", planes.len());
    let len = planes[0].len();
    assert!(
        planes.iter().all(|p| p.len() == len) && alpha.is_none_or(|a| a.len() == len),
        "planes of different sizes"
    );
    let opaque = |i: usize| alpha.is_none_or(|a| a.as_slice()[i] >= 0.5);
    (0..len)
        .filter(|&i| opaque(i))
        .map(|i| match planes {
            [gray] => {
                let v = gray.as_slice()[i];
                Rgb8::from_linear([v, v, v])
            }
            _ => Rgb8::from_linear([0, 1, 2].map(|c| planes[c].as_slice()[i])),
        })
        .collect()
}

/// The distinct colors of some pixels with how many pixels have each, in color order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Histogram {
    pub colors: Vec<Rgb8>,
    pub counts: Vec<u32>,
}

impl Histogram {
    pub fn new(pixels: &[Rgb8]) -> Self {
        let mut sorted = pixels.to_vec();
        sorted.sort_unstable();
        let mut histogram = Self::default();
        for c in sorted {
            if histogram.colors.last() == Some(&c) {
                *histogram.counts.last_mut().expect("a count for each color") += 1;
            } else {
                histogram.colors.push(c);
                histogram.counts.push(1);
            }
        }
        histogram
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    /// The colors with their counts.
    pub fn iter(&self) -> impl Iterator<Item = (Rgb8, u32)> + '_ {
        self.colors.iter().copied().zip(self.counts.iter().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_distinct_colors_and_skips_transparent_pixels() {
        let red = Plane::from_vec(4, 1, vec![1.0, 0.0, 1.0, 1.0]).unwrap();
        let zero = Plane::new(4, 1, 0.0f32);
        let alpha = Plane::from_vec(4, 1, vec![1.0, 1.0, 1.0, 0.2]).unwrap();
        let px = pixels(&[red, zero.clone(), zero], Some(&alpha));
        assert_eq!(px, [Rgb8::new(255, 0, 0), Rgb8::BLACK, Rgb8::new(255, 0, 0)]);
        let h = Histogram::new(&px);
        assert_eq!(h.colors, [Rgb8::BLACK, Rgb8::new(255, 0, 0)]);
        assert_eq!(h.counts, [1, 2]);
    }
}
