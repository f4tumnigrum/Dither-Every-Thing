//! Color by channels and by inks.
//!
//! - **Per-channel dithering**: each channel of RGB, or each ink of CMY, dithered on its own to `n`
//!   levels by any tone method, onto the palette of every combination of levels. Ordered maps give
//!   multi-level ordered dithering per channel.
//! - **Duotones and tritones**: 1 to 3 inks on paper, with their overprints, as a palette ordered
//!   by tone for any tone method.

use dither_base::{CancelToken, Plane};
use dither_color::{Palette, Rgb8, Space, luminance, transfer};

use crate::{Error, Method, Quantize, ToneRamp, dither};

/// What the channels are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChannelModel {
    /// Red, green and blue light: thresholds grow light.
    #[default]
    Rgb,
    /// Cyan, magenta and yellow ink coverage, `1 − R` and so on: thresholds grow ink, so ordered
    /// patterns cluster ink rather than light.
    Cmy,
}

/// Per-channel dithering.
#[derive(Debug, Clone, PartialEq)]
pub struct Channels {
    pub model: ChannelModel,
    /// Levels of each channel, at least 2; their product, the palette's size, at most 256.
    pub levels: [u8; 3],
    /// The tone method run on each channel.
    pub method: Method,
}

impl Channels {
    fn check(&self) -> Result<(), Error> {
        let colors: usize = self.levels.iter().map(|&l| usize::from(l)).product();
        if self.levels.iter().any(|&l| l < 2) || colors > 256 {
            return Err(Error::Invalid(format!(
                "levels {:?}: each needs 2 or more, and at most 256 colors in all",
                self.levels
            )));
        }
        Ok(())
    }

    /// The channel value, `0..=1` in the input's encoding, of level `level` of channel `k`.
    fn value(&self, k: usize, level: u8) -> f32 {
        let v = f32::from(level) / f32::from(self.levels[k] - 1);
        match self.model {
            ChannelModel::Rgb => v,
            ChannelModel::Cmy => 1.0 - v,
        }
    }

    /// The palette the indices refer to: index `(l₀ · n₁ + l₁) · n₂ + l₂` for levels `l` of the
    /// channels. `space` is the encoding of the channel values, sRGB or linear light; OKLab is not
    /// made of channels and reads as sRGB.
    ///
    /// # Panics
    /// If the levels are out of range.
    pub fn palette(&self, space: Space) -> Palette {
        self.check().expect("valid levels");
        let [n0, n1, n2] = self.levels;
        let byte = |v: f32| match space {
            Space::Linear => transfer::encode_u8(v),
            _ => (v.clamp(0.0, 1.0) * 255.0).round() as u8,
        };
        let mut colors = Vec::new();
        for a in 0..n0 {
            for b in 0..n1 {
                for c in 0..n2 {
                    colors.push(Rgb8::new(
                        byte(self.value(0, a)),
                        byte(self.value(1, b)),
                        byte(self.value(2, c)),
                    ));
                }
            }
        }
        Palette::new(colors).expect("at most 256 colors")
    }
}

/// Dithers three channel planes, `0..=1` in an RGB encoding, each on its own. `origin` places the
/// input in the whole image, as for [`dither`].
pub fn channels(
    input: [&Plane<f32>; 3],
    c: &Channels,
    origin: [u32; 2],
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    c.check()?;
    let [a, b, d] = input;
    if (b.width(), b.height()) != (a.width(), a.height()) || (d.width(), d.height()) != (a.width(), a.height()) {
        return Err(Error::Mismatch);
    }
    let mut levels = Vec::with_capacity(3);
    for (k, plane) in input.into_iter().enumerate() {
        let n = usize::from(c.levels[k]);
        // Levels of the channel itself, light or ink: level `l` sits at `l / (n − 1)`.
        let ramp = ToneRamp::from_tones(&(0..n).map(|l| l as f32 / (n - 1) as f32).collect::<Vec<_>>());
        let amounts;
        let source = match c.model {
            ChannelModel::Rgb => plane,
            ChannelModel::Cmy => {
                amounts = plane.map(|v| 1.0 - v);
                &amounts
            }
        };
        let quantize = Quantize::Tone {
            input: source,
            ramp: &ramp,
        };
        levels.push(dither(quantize, &c.method, origin, cancel)?);
    }
    let [n1, n2] = [c.levels[1], c.levels[2]];
    let (l0, l1, l2) = (&levels[0], &levels[1], &levels[2]);
    let mut out = Plane::new(a.width(), a.height(), 0u8);
    for (i, o) in out.as_mut_slice().iter_mut().enumerate() {
        let (p, q, r) = (l0.as_slice()[i], l1.as_slice()[i], l2.as_slice()[i]);
        *o = (p * n1 + q) * n2 + r;
    }
    Ok(out)
}

/// The colors of 1 to 3 inks printed on `paper`, ordered by luminance, lightest first, for a
/// [`ToneRamp`]: duotones and tritones. The paper is a color too. With `overprint`, each overlap of
/// two or three inks is a color of its own, their transmittances multiplied in linear light (as
/// inks absorb); without, the inks only sit side by side.
///
/// # Panics
/// If `inks` is empty or has more than 3 colors.
pub fn inks(paper: Rgb8, inks: &[Rgb8], overprint: bool) -> Palette {
    assert!((1..=3).contains(&inks.len()), "{} inks", inks.len());
    let paper_linear = paper.linear();
    let mut colors: Vec<Rgb8> = vec![paper];
    let combos = 1usize << inks.len();
    for set in 1..combos {
        if !overprint && set.count_ones() > 1 {
            continue;
        }
        let mut c = paper_linear;
        for (k, ink) in inks.iter().enumerate() {
            if set & (1 << k) != 0 {
                // An ink's transmittance is its color over white paper.
                let t = ink.linear();
                for j in 0..3 {
                    c[j] *= t[j];
                }
            }
        }
        colors.push(Rgb8::from_linear(c));
    }
    let lum = |c: &Rgb8| luminance(c.linear());
    // Stable, so equal tones keep the order above.
    colors.sort_by(|a, b| lum(b).total_cmp(&lum(a)));
    Palette::new(colors).expect("at most 8 colors")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, Matrix, Method};
    use std::sync::Arc;

    fn bayer() -> Method {
        Method::Ordered {
            map: Map::Matrix(Arc::new(Matrix::bayer(2))),
            spread: None,
        }
    }

    #[test]
    fn channels_index_the_palette_of_their_levels() {
        let c = Channels {
            model: ChannelModel::Rgb,
            levels: [3, 4, 2],
            method: bayer(),
        };
        let palette = c.palette(Space::Srgb);
        assert_eq!(palette.len(), 24);
        // Exact levels come back as themselves.
        let [r, g, b] = [0.5f32, 1.0 / 3.0, 1.0].map(|v| Plane::new(4, 4, v));
        let out = channels([&r, &g, &b], &c, [0, 0], &CancelToken::never()).unwrap();
        // Levels (1, 1, 1) of (3, 4, 2).
        let expected = (4 + 1) * 2 + 1;
        assert!(out.as_slice().iter().all(|&i| i == expected));
        assert_eq!(palette.colors()[usize::from(expected)], Rgb8::new(128, 85, 255));
    }

    #[test]
    fn channels_keep_the_average_of_each_channel() {
        for model in [ChannelModel::Rgb, ChannelModel::Cmy] {
            let c = Channels {
                model,
                levels: [2, 2, 2],
                method: bayer(),
            };
            let palette = c.palette(Space::Srgb);
            let [r, g, b] = [0.25f32, 0.5, 0.75].map(|v| Plane::new(8, 8, v));
            let out = channels([&r, &g, &b], &c, [0, 0], &CancelToken::never()).unwrap();
            for (k, want) in [0.25f32, 0.5, 0.75].into_iter().enumerate() {
                let mean = out
                    .as_slice()
                    .iter()
                    .map(|&i| {
                        let color = palette.colors()[usize::from(i)];
                        f32::from([color.r, color.g, color.b][k]) / 255.0
                    })
                    .sum::<f32>()
                    / 64.0;
                assert!((mean - want).abs() < 1e-6, "{model:?} channel {k}: {mean}");
            }
        }
    }

    #[test]
    fn cmy_patterns_mirror_rgb_patterns() {
        let method = bayer();
        let rgb = Channels {
            model: ChannelModel::Rgb,
            levels: [2, 2, 2],
            method: method.clone(),
        };
        let cmy = Channels {
            model: ChannelModel::Cmy,
            ..rgb.clone()
        };
        let p = Plane::new(4, 4, 0.25f32);
        let lit = |c: &Channels| {
            let out = channels([&p, &p, &p], c, [0, 0], &CancelToken::never()).unwrap();
            let palette = c.palette(Space::Srgb);
            out.map(|i| palette.colors()[usize::from(i)].r > 0)
        };
        // A quarter of the cells light up either way, in different places.
        let (a, b) = (lit(&rgb), lit(&cmy));
        assert_eq!(a.as_slice().iter().filter(|&&v| v).count(), 4);
        assert_eq!(b.as_slice().iter().filter(|&&v| v).count(), 4);
        assert_ne!(a, b);
    }

    #[test]
    fn too_many_levels_are_refused() {
        let c = Channels {
            model: ChannelModel::Rgb,
            levels: [7, 7, 7],
            method: bayer(),
        };
        let p = Plane::new(1, 1, 0.5f32);
        assert!(matches!(
            channels([&p, &p, &p], &c, [0, 0], &CancelToken::never()),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn inks_overprint_darker_than_either() {
        let paper = Rgb8::WHITE;
        let (cyan, pink) = (Rgb8::new(0, 160, 220), Rgb8::new(255, 70, 160));
        let two = inks(paper, &[cyan, pink], true);
        assert_eq!(two.len(), 4);
        assert_eq!(two.colors()[0], paper);
        let darkest = two.colors()[3];
        assert!(darkest.r < cyan.r.max(1) + 1 && darkest.g < pink.g && darkest.b < cyan.b);
        assert_eq!(inks(paper, &[cyan, pink], false).len(), 3);
        assert_eq!(inks(paper, &[cyan, pink, Rgb8::new(250, 220, 0)], true).len(), 8);
    }
}
