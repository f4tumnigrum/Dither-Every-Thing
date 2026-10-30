//! Colour adjustments: hue/saturation/lightness (optionally for one range of hues) and vibrance.

use dither_base::{CancelToken, Cancelled, Image};
use dither_color::transfer::{linear_to_srgb_fast, srgb_to_linear};
use dither_color::{linear_to_oklab, oklab_to_linear};

use crate::pixel::map_rgb;

/// HSL (`h` in `0..1` turns, `s`, `l` in `0..=1`) of an encoded colour in `0..=1`.
pub fn rgb_to_hsl([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= 1e-7 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if r >= g && r >= b {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if g >= b {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, s, l]
}

/// The encoded colour of an HSL triple from [`rgb_to_hsl`].
pub fn hsl_to_rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    if s <= 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |t: f32| {
        let t = t - t.floor();
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
}

/// A range of hues, in degrees, that [`HueSaturation`] limits itself to: full strength within
/// `width` of `center`, fading linearly to nothing over `feather` more, as Photoshop's hue ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HueRange {
    pub center: f32,
    pub width: f32,
    pub feather: f32,
}

impl HueRange {
    /// Photoshop's six presets: 30° at full strength, 30° of feather each side.
    pub const fn preset(center: f32) -> Self {
        Self {
            center,
            width: 15.0,
            feather: 30.0,
        }
    }

    pub const REDS: HueRange = HueRange::preset(0.0);
    pub const YELLOWS: HueRange = HueRange::preset(60.0);
    pub const GREENS: HueRange = HueRange::preset(120.0);
    pub const CYANS: HueRange = HueRange::preset(180.0);
    pub const BLUES: HueRange = HueRange::preset(240.0);
    pub const MAGENTAS: HueRange = HueRange::preset(300.0);

    /// How much a hue of `degrees` is in the range, `0..=1`.
    pub fn weight(&self, degrees: f32) -> f32 {
        let d = (degrees - self.center).rem_euclid(360.0);
        let d = d.min(360.0 - d);
        if d <= self.width {
            1.0
        } else if self.feather > 0.0 {
            (1.0 - (d - self.width) / self.feather).max(0.0)
        } else {
            0.0
        }
    }
}

/// Hue/saturation/lightness as GIMP and Photoshop do it, in HSL of sRGB-encoded values: rotate
/// the hue, scale the saturation, then move towards white (positive lightness) or black. Limited
/// to a [`HueRange`], the changes scale with each colour's weight in the range, and fade out for
/// colours within 0.1 of gray, whose hue means nothing. Results clip to `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HueSaturation {
    /// Degrees.
    pub hue: f32,
    /// `-1` removes colour, `1` doubles saturation.
    pub saturation: f32,
    /// `-1` black, `1` white.
    pub lightness: f32,
    pub range: Option<HueRange>,
}

impl HueSaturation {
    pub fn is_identity(&self) -> bool {
        self.hue.rem_euclid(360.0) == 0.0 && self.saturation == 0.0 && self.lightness == 0.0
    }

    /// The change to one encoded colour.
    pub fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        let rgb = rgb.map(|v| v.clamp(0.0, 1.0));
        let [h, s, l] = rgb_to_hsl(rgb);
        let w = match &self.range {
            None => 1.0,
            Some(range) => {
                let chroma = rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]);
                range.weight(h * 360.0) * (chroma / 0.1).min(1.0)
            }
        };
        if w <= 0.0 {
            return rgb;
        }
        let s = (s * (1.0 + self.saturation.clamp(-1.0, 1.0) * w)).clamp(0.0, 1.0);
        let out = hsl_to_rgb([h + self.hue / 360.0 * w, s, l]);
        let k = self.lightness.clamp(-1.0, 1.0) * w;
        out.map(|v| if k > 0.0 { v + (1.0 - v) * k } else { v * (1.0 + k) })
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let this = *self;
        map_rgb(image, cancel, move |rgb| {
            this.map(rgb.map(linear_to_srgb_fast)).map(srgb_to_linear)
        })
    }
}

/// The OKLab chroma treated as fully saturated: about that of sRGB's magenta.
const FULL_CHROMA: f32 = 0.32;

/// Vibrance and saturation in OKLCh (Ottosson 2020), which keeps hue and perceived lightness while
/// chroma changes. Vibrance scales chroma by `1 + vibrance · (1 − c/0.32)`, so dull colours gain
/// (or, below zero, lose) the most and saturated ones barely move; saturation scales all chroma
/// alike. A colour inside sRGB's gamut is pulled back towards gray along its hue until it stays
/// inside, so nothing clips to a different hue.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vibrance {
    /// `-1..=1`.
    pub vibrance: f32,
    /// `-1..=1`; `-1` removes colour.
    pub saturation: f32,
}

fn in_gamut(rgb: [f32; 3]) -> bool {
    rgb.iter().all(|v| (-1e-5..=1.0 + 1e-5).contains(v))
}

impl Vibrance {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// The change to one linear-light colour.
    pub fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [l, a, b] = linear_to_oklab(rgb);
        let c = (a * a + b * b).sqrt();
        if c <= 1e-6 {
            return rgb;
        }
        let relative = (c / FULL_CHROMA).min(1.0);
        let k = ((1.0 + self.saturation.clamp(-1.0, 1.0)) * (1.0 + self.vibrance.clamp(-1.0, 1.0) * (1.0 - relative)))
            .max(0.0);
        let at = |k: f32| oklab_to_linear([l, a * k, b * k]);
        let out = at(k);
        if in_gamut(out) || !in_gamut(rgb) {
            return out;
        }
        // The largest scale that stays in gamut, between gray (0) and k.
        let (mut lo, mut hi) = (0.0f32, k);
        for _ in 0..14 {
            let mid = (lo + hi) / 2.0;
            if in_gamut(at(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        at(lo).map(|v| v.clamp(0.0, 1.0))
    }

    /// Whether this leaves `image` as it is: no change, or a gray image.
    pub fn is_identity_for(&self, image: &Image) -> bool {
        self.is_identity() || image.color_planes().len() == 1
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let this = *self;
        map_rgb(image, cancel, move |rgb| this.map(rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
    }

    #[test]
    fn hsl_round_trips_and_knows_red() {
        assert!(close(rgb_to_hsl([1.0, 0.0, 0.0]), [0.0, 1.0, 0.5], 1e-6));
        assert!(close(rgb_to_hsl([0.0, 0.0, 1.0]), [2.0 / 3.0, 1.0, 0.5], 1e-6));
        for rgb in [[0.2, 0.7, 0.4], [0.9, 0.1, 0.5], [0.3, 0.3, 0.3], [1.0, 0.9, 0.0]] {
            assert!(close(hsl_to_rgb(rgb_to_hsl(rgb)), rgb, 1e-5), "{rgb:?}");
        }
    }

    #[test]
    fn hue_rotation_and_ranges() {
        let turn = HueSaturation {
            hue: 120.0,
            ..HueSaturation::default()
        };
        assert!(close(turn.map([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0], 1e-5));
        let reds_only = HueSaturation {
            saturation: -1.0,
            range: Some(HueRange::REDS),
            ..HueSaturation::default()
        };
        let red = reds_only.map([0.9, 0.1, 0.1]);
        assert!(close(red, [0.5; 3], 1e-5), "{red:?}");
        assert!(close(reds_only.map([0.1, 0.1, 0.9]), [0.1, 0.1, 0.9], 1e-6));
        assert!((HueRange::REDS.weight(350.0) - 1.0).abs() < 1e-6);
        assert!((HueRange::REDS.weight(30.0) - 0.5).abs() < 1e-6);
        assert_eq!(HueRange::REDS.weight(90.0), 0.0);
        let white = HueSaturation {
            lightness: 1.0,
            ..HueSaturation::default()
        };
        assert!(close(white.map([0.2, 0.4, 0.6]), [1.0; 3], 1e-6));
    }

    #[test]
    fn vibrance_favours_dull_colours_and_stays_in_gamut() {
        let v = Vibrance {
            vibrance: 1.0,
            saturation: 0.0,
        };
        let chroma = |rgb: [f32; 3]| {
            let [_, a, b] = linear_to_oklab(rgb);
            (a * a + b * b).sqrt()
        };
        let dull = [0.3, 0.25, 0.22];
        let vivid = [0.8, 0.05, 0.05];
        let gain = |rgb| chroma(v.map(rgb)) / chroma(rgb);
        assert!(gain(dull) > gain(vivid), "{} {}", gain(dull), gain(vivid));
        let pushed = Vibrance {
            vibrance: 0.0,
            saturation: 1.0,
        }
        .map(vivid);
        assert!(pushed.iter().all(|c| (0.0..=1.0).contains(c)), "{pushed:?}");
        assert!(close(v.map([0.4; 3]), [0.4; 3], 1e-6));
        let gray = Vibrance {
            vibrance: 0.0,
            saturation: -1.0,
        }
        .map([0.5, 0.2, 0.1]);
        assert!((gray[0] - gray[2]).abs() < 1e-3, "{gray:?}");
    }
}
