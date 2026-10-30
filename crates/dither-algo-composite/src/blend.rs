//! Blend modes and "over" compositing, after the W3C *Compositing and Blending Level 1*
//! recommendation (2015), evaluated in linear light.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};
use dither_color::luminance;

use crate::{BAND, Error, same_size};

/// How a layer's color combines with the color under it, before opacity and alpha mix the result
/// in. The separable modes act on each channel alone; hue, saturation, color and luminosity act
/// on whole colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Add,
    Subtract,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub const ALL: [BlendMode; 18] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::Difference,
        Self::Exclusion,
        Self::Add,
        Self::Subtract,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::SoftLight => "soft-light",
            Self::HardLight => "hard-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft light",
            Self::HardLight => "Hard light",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
            Self::ColorDodge => "Color dodge",
            Self::ColorBurn => "Color burn",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// Whether the mode works channel by channel.
    pub const fn is_separable(self) -> bool {
        !matches!(self, Self::Hue | Self::Saturation | Self::Color | Self::Luminosity)
    }

    /// `B(cb, cs)` for one channel: `cb` the backdrop (base), `cs` the source (layer), both in
    /// `0..=1`. Non-separable modes return `cs`, as [`BlendMode::Normal`] does; use
    /// [`BlendMode::color`] for them.
    #[inline]
    pub fn channel(self, cb: f32, cs: f32) -> f32 {
        match self {
            Self::Multiply => cb * cs,
            Self::Screen => screen(cb, cs),
            Self::Overlay => hard_light(cs, cb),
            Self::SoftLight => soft_light(cb, cs),
            Self::HardLight => hard_light(cb, cs),
            Self::Difference => (cb - cs).abs(),
            Self::Exclusion => cb + cs - 2.0 * cb * cs,
            Self::Add => (cb + cs).min(1.0),
            Self::Subtract => (cb - cs).max(0.0),
            Self::Darken => cb.min(cs),
            Self::Lighten => cb.max(cs),
            Self::ColorDodge => {
                if cb == 0.0 {
                    0.0
                } else if cs >= 1.0 {
                    1.0
                } else {
                    (cb / (1.0 - cs)).min(1.0)
                }
            }
            Self::ColorBurn => {
                if cb >= 1.0 {
                    1.0
                } else if cs == 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - cb) / cs).min(1.0)
                }
            }
            _ => cs,
        }
    }

    /// `B(Cb, Cs)` for a whole color, each channel in `0..=1`.
    #[inline]
    pub fn color(self, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Normal => cs,
            Self::Hue => set_lum(set_sat(cs, sat(cb)), luminance(cb)),
            Self::Saturation => set_lum(set_sat(cb, sat(cs)), luminance(cb)),
            Self::Color => set_lum(cs, luminance(cb)),
            Self::Luminosity => set_lum(cb, luminance(cs)),
            _ => [0, 1, 2].map(|i| self.channel(cb[i], cs[i])),
        }
    }
}

#[inline]
fn screen(cb: f32, cs: f32) -> f32 {
    cb + cs - cb * cs
}

#[inline]
fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb * 2.0 * cs
    } else {
        screen(cb, 2.0 * cs - 1.0)
    }
}

/// The W3C soft light, which follows Pegtop's formula for dark sources and a square-root curve
/// for light ones.
#[inline]
fn soft_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
    } else {
        let d = if cb <= 0.25 {
            ((16.0 * cb - 12.0) * cb + 4.0) * cb
        } else {
            cb.sqrt()
        };
        cb + (2.0 * cs - 1.0) * (d - cb)
    }
}

/// Brings a color with the right luminance back into `0..=1` by moving it towards its gray.
fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = luminance(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut c = c;
    if n < 0.0 && l - n > 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 && x - l > 0.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - luminance(c);
    clip_color(c.map(|v| v + d))
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` with its largest channel at `s`, its smallest at 0 and the middle one scaled between.
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let [lo, mid, hi] = order;
    let mut out = [0.0; 3];
    if c[hi] > c[lo] {
        out[mid] = (c[mid] - c[lo]) * s / (c[hi] - c[lo]);
        out[hi] = s;
    }
    out
}

/// How a layer goes on top of a base.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blend {
    pub mode: BlendMode,
    /// Multiplies the layer's alpha, `0..=1`.
    pub opacity: f32,
    /// Keeps the base's alpha, so the layer shows only where the base is (a clipping mask);
    /// otherwise the layer goes over the base and can cover its transparent parts.
    pub clip: bool,
}

impl Default for Blend {
    fn default() -> Self {
        Self {
            mode: BlendMode::Normal,
            opacity: 1.0,
            clip: false,
        }
    }
}

/// The color channels of row `y` as three slices, gray repeated, and its alpha if it has one.
fn rows(image: &Image, y: u32) -> ([&[f32]; 3], Option<&[f32]>) {
    let planes = image.color_planes();
    let color = match planes {
        [gray] => [gray.row(y); 3],
        _ => [planes[0].row(y), planes[1].row(y), planes[2].row(y)],
    };
    (color, image.alpha().map(|a| a.row(y)))
}

/// `layer` composited over `base` with `blend`, where `mask` (if any) multiplies the layer's
/// alpha. All three must be the same size.
///
/// The blend function sees colors clamped to `0..=1`; with [`BlendMode::Normal`] the layer's
/// values pass through as they are. Following the W3C model, where the base is transparent the
/// layer shows unblended. The result has the base's alpha channel (opaque if it has none), and is
/// gray when both inputs are.
pub fn blend(
    base: &Image,
    layer: &Image,
    mask: Option<&Plane<f32>>,
    blend: Blend,
    cancel: &CancelToken,
) -> Result<Image, Error> {
    let size = (base.width(), base.height());
    same_size(size, (layer.width(), layer.height()))?;
    if let Some(mask) = mask {
        same_size(size, (mask.width(), mask.height()))?;
    }
    let width = size.0 as usize;
    let opacity = blend.opacity.clamp(0.0, 1.0);
    let mode = blend.mode;
    let mut out = vec![[0.0f32; 4]; width * size.1 as usize];
    try_for_each_band(&mut out, width, BAND, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(width).enumerate() {
            let y = (first + i) as u32;
            let (cb_rows, ab_row) = rows(base, y);
            let (cs_rows, as_row) = rows(layer, y);
            let mask_row = mask.map(|m| m.row(y));
            for (x, px) in row.iter_mut().enumerate() {
                let cb = [cb_rows[0][x], cb_rows[1][x], cb_rows[2][x]];
                let cs = [cs_rows[0][x], cs_rows[1][x], cs_rows[2][x]];
                let ab = ab_row.map_or(1.0, |a| a[x].clamp(0.0, 1.0));
                let coverage = mask_row.map_or(1.0, |m| m[x].clamp(0.0, 1.0));
                let a_s = as_row.map_or(1.0, |a| a[x].clamp(0.0, 1.0)) * opacity * coverage;
                // Where the base is transparent the layer keeps its own color (W3C §5.8).
                let mixed = if mode == BlendMode::Normal {
                    cs
                } else {
                    let b = mode.color(cb.map(|v| v.clamp(0.0, 1.0)), cs.map(|v| v.clamp(0.0, 1.0)));
                    [0, 1, 2].map(|c| (1.0 - ab) * cs[c] + ab * b[c])
                };
                let (alpha, color) = if blend.clip {
                    // Source-atop: the base's alpha stays and the layer tints what is there.
                    (ab, [0, 1, 2].map(|c| a_s * mixed[c] + (1.0 - a_s) * cb[c]))
                } else {
                    let ao = a_s + ab * (1.0 - a_s);
                    let premultiplied = [0, 1, 2].map(|c| a_s * mixed[c] + (1.0 - a_s) * ab * cb[c]);
                    let color = if ao > 0.0 {
                        premultiplied.map(|v| v / ao)
                    } else {
                        [0.0; 3]
                    };
                    (ao, color)
                };
                *px = [color[0], color[1], color[2], alpha];
            }
        }
        Ok::<(), Error>(())
    })?;
    let gray = base.layout().color_channels() == 1 && layer.layout().color_channels() == 1;
    let alpha = base.layout().has_alpha();
    let layout = match (gray, alpha) {
        (true, false) => Layout::Gray,
        (true, true) => Layout::GrayAlpha,
        (false, false) => Layout::Rgb,
        (false, true) => Layout::Rgba,
    };
    let channels: &[usize] = match layout {
        Layout::Gray => &[0],
        Layout::GrayAlpha => &[0, 3],
        Layout::Rgb => &[0, 1, 2],
        Layout::Rgba => &[0, 1, 2, 3],
    };
    let planes = channels
        .iter()
        .map(|&c| Plane::from_vec(size.0, size.1, out.iter().map(|p| p[c]).collect()).expect("same size"))
        .collect();
    Ok(Image::new(layout, Transfer::Linear, planes).expect("planes match the layout"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn names_round_trip() {
        for mode in BlendMode::ALL {
            assert_eq!(BlendMode::from_name(mode.name()), Some(mode));
        }
    }

    #[test]
    fn separable_modes_at_known_points() {
        // (mode, cb, cs, expected) from the W3C formulas.
        let cases = [
            (BlendMode::Multiply, 0.5, 0.5, 0.25),
            (BlendMode::Screen, 0.5, 0.5, 0.75),
            (BlendMode::Overlay, 0.25, 0.8, 0.4),
            (BlendMode::Overlay, 0.75, 0.2, 0.6),
            (BlendMode::HardLight, 0.8, 0.25, 0.4),
            (BlendMode::HardLight, 0.2, 0.75, 0.6),
            (BlendMode::SoftLight, 0.5, 0.25, 0.375),
            (BlendMode::SoftLight, 0.25, 0.75, 0.375),
            (BlendMode::SoftLight, 0.125, 1.0, 0.343_75),
            (BlendMode::Difference, 0.2, 0.7, 0.5),
            (BlendMode::Exclusion, 0.5, 0.5, 0.5),
            (BlendMode::Exclusion, 0.2, 0.7, 0.62),
            (BlendMode::Add, 0.6, 0.7, 1.0),
            (BlendMode::Add, 0.2, 0.3, 0.5),
            (BlendMode::Subtract, 0.6, 0.2, 0.4),
            (BlendMode::Subtract, 0.2, 0.6, 0.0),
            (BlendMode::Darken, 0.3, 0.6, 0.3),
            (BlendMode::Lighten, 0.3, 0.6, 0.6),
            (BlendMode::ColorDodge, 0.25, 0.5, 0.5),
            (BlendMode::ColorDodge, 0.0, 1.0, 0.0),
            (BlendMode::ColorDodge, 0.5, 1.0, 1.0),
            (BlendMode::ColorDodge, 0.75, 0.5, 1.0),
            (BlendMode::ColorBurn, 0.75, 0.5, 0.5),
            (BlendMode::ColorBurn, 1.0, 0.0, 1.0),
            (BlendMode::ColorBurn, 0.5, 0.0, 0.0),
            (BlendMode::ColorBurn, 0.25, 0.5, 0.0),
        ];
        for (mode, cb, cs, expected) in cases {
            let got = mode.channel(cb, cs);
            assert!(
                close(got, expected),
                "{} ({cb}, {cs}) = {got}, not {expected}",
                mode.name()
            );
        }
    }

    #[test]
    fn non_separable_modes_keep_what_they_promise() {
        let red = [0.8, 0.1, 0.1];
        let gray = [0.4, 0.4, 0.4];
        // Luminosity takes the layer's luminance and the base's hue.
        let lum = BlendMode::Luminosity.color(red, gray);
        assert!(close(luminance(lum), 0.4));
        assert!(lum[0] > lum[1] && close(lum[1], lum[2]));
        // Color takes the layer's hue and saturation and the base's luminance.
        let col = BlendMode::Color.color(gray, red);
        assert!(close(luminance(col), 0.4));
        assert!(col[0] > col[1]);
        // A gray layer has no saturation to give.
        assert_eq!(
            BlendMode::Saturation.color(red, gray),
            set_lum([0.0; 3], luminance(red))
        );
        assert!(close(sat(BlendMode::Saturation.color(red, gray)), 0.0));
        // Hue of a gray layer over gray stays gray at the base's luminance.
        let hue = BlendMode::Hue.color(gray, [0.1, 0.1, 0.1]);
        assert!(hue.iter().all(|&v| close(v, 0.4)));
        // A known point: hue of pure green onto mid red.
        let h = BlendMode::Hue.color([0.5, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(close(h[0], 0.0) && close(h[2], 0.0));
        assert!(close(luminance(h), luminance([0.5, 0.0, 0.0])));
    }

    fn solid(layout: Layout, values: &[f32]) -> Image {
        let planes = values.iter().map(|&v| Plane::new(3, 2, v)).collect();
        Image::new(layout, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn opacity_ends_give_the_layer_and_the_base() {
        let base = solid(Layout::Rgb, &[0.1, 0.5, 0.9]);
        let layer = solid(Layout::Rgb, &[0.7, 0.3, 0.2]);
        let never = CancelToken::never();
        let full = blend(&base, &layer, None, Blend::default(), &never).unwrap();
        assert_eq!(full, layer);
        let none = blend(
            &base,
            &layer,
            None,
            Blend {
                opacity: 0.0,
                ..Blend::default()
            },
            &never,
        )
        .unwrap();
        assert_eq!(none, base);
    }

    #[test]
    fn alpha_composites_over() {
        let base = solid(Layout::GrayAlpha, &[1.0, 0.5]);
        let layer = solid(Layout::GrayAlpha, &[0.0, 0.5]);
        let never = CancelToken::never();
        let out = blend(&base, &layer, None, Blend::default(), &never).unwrap();
        assert_eq!(out.layout(), Layout::GrayAlpha);
        // αo = 0.5 + 0.5 × 0.5; Co = (0.5 × 0 + 0.5 × 0.5 × 1) / 0.75.
        assert!(close(out.alpha().unwrap().get(0, 0), 0.75));
        assert!(close(out.planes()[0].get(0, 0), 1.0 / 3.0));
        let clipped = blend(
            &base,
            &layer,
            None,
            Blend {
                clip: true,
                ..Blend::default()
            },
            &never,
        )
        .unwrap();
        assert!(close(clipped.alpha().unwrap().get(0, 0), 0.5));
        assert!(close(clipped.planes()[0].get(0, 0), 0.5));
    }

    #[test]
    fn masks_scale_the_layer_and_sizes_must_match() {
        let base = solid(Layout::Gray, &[0.0]);
        let layer = solid(Layout::Gray, &[1.0]);
        let mask = Plane::from_fn(3, 2, |x, _| x as f32 / 2.0);
        let never = CancelToken::never();
        let out = blend(&base, &layer, Some(&mask), Blend::default(), &never).unwrap();
        assert_eq!(out.planes()[0].row(0), &[0.0, 0.5, 1.0]);
        let small = Plane::new(2, 2, 1.0);
        assert!(matches!(
            blend(&base, &layer, Some(&small), Blend::default(), &never),
            Err(Error::Size { .. })
        ));
    }
}
