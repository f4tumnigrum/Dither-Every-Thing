//! Tone mapping for high-dynamic-range files (OpenEXR, Radiance HDR), which store scene light
//! without an upper bound. Dithering needs display values, so they are mapped into `0..=1` first.

use dither_base::Image;
use dither_color::luminance;

/// How scene light above 1 is brought into `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToneMap {
    /// Keep scene-linear values, above 1 included, for graphs that tone map themselves.
    None,
    /// Clamp to `0..=1`.
    Clip,
    /// `L / (1 + L)` on luminance, scaling the color by the same factor so hues hold
    /// (Reinhard, Stark, Shirley and Ferwerda 2002, "Photographic tone reproduction").
    #[default]
    Reinhard,
    /// The ACES filmic curve per channel, as fitted by Narkowicz (2015, "ACES filmic tone mapping
    /// curve"): more contrast and highlights that roll off to white.
    Aces,
}

impl ToneMap {
    pub const ALL: [ToneMap; 4] = [Self::None, Self::Clip, Self::Reinhard, Self::Aces];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Clip => "clip",
            Self::Reinhard => "reinhard",
            Self::Aces => "aces",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    fn aces(x: f32) -> f32 {
        let x = x.max(0.0);
        (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    }

    /// Maps the color planes of `image` in place after scaling by `2^exposure`. Alpha is left alone.
    pub fn apply(self, image: &mut Image, exposure: f32) {
        let gain = libm::exp2f(exposure);
        let color = image.layout().color_channels();
        let n = (image.width() * image.height()) as usize;
        if self == Self::Reinhard && color == 3 {
            for i in 0..n {
                let rgb = [0, 1, 2].map(|c| image.planes()[c].as_slice()[i].max(0.0) * gain);
                let l = luminance(rgb);
                let scale = if l > 0.0 { 1.0 / (1.0 + l) } else { 1.0 };
                for (c, v) in rgb.iter().enumerate() {
                    image.samples_mut(c)[i] = (v * scale).clamp(0.0, 1.0);
                }
            }
            return;
        }
        for c in 0..color {
            for v in image.samples_mut(c) {
                let x = *v * gain;
                *v = match self {
                    Self::None => x,
                    Self::Clip => x.clamp(0.0, 1.0),
                    Self::Reinhard => {
                        let x = x.max(0.0);
                        x / (1.0 + x)
                    }
                    Self::Aces => Self::aces(x),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Plane, Transfer};

    fn image(v: f32) -> Image {
        Image::new(Layout::Rgb, Transfer::Linear, vec![Plane::new(1, 1, v); 3]).unwrap()
    }

    #[test]
    fn curves_bring_light_into_range() {
        for t in [ToneMap::Clip, ToneMap::Reinhard, ToneMap::Aces] {
            let mut bright = image(40.0);
            t.apply(&mut bright, 0.0);
            let v = bright.planes()[0].get(0, 0);
            assert!((0.9..=1.0).contains(&v), "{t:?}: {v}");
        }
        let mut kept = image(4.0);
        ToneMap::None.apply(&mut kept, 1.0);
        assert!((kept.planes()[0].get(0, 0) - 8.0).abs() < 1e-6);
        let mut mid = image(1.0);
        ToneMap::Reinhard.apply(&mut mid, 0.0);
        assert!((mid.planes()[1].get(0, 0) - 0.5).abs() < 1e-6);
    }
}
