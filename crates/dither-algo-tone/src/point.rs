//! Point adjustments: each output pixel depends only on the same input pixel.

use std::f32::consts::FRAC_PI_4;

use dither_base::{CancelToken, Cancelled, Image};
use dither_color::transfer::{linear_to_srgb, linear_to_srgb_fast, srgb_to_linear};
use dither_color::{linear_to_oklab, luminance};

use crate::encoding::{Encoding, Lut1};
use crate::pixel::{map_rgb, map_samples, map_to_gray};

/// Exposure in linear light, as a camera would have taken it: `v · 2^stops + offset`. Not clamped,
/// so highlights keep their values for later stages.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Exposure {
    /// `+1` doubles the light.
    pub stops: f32,
    /// Added in linear light after the gain; lifts or crushes the shadows most.
    pub offset: f32,
}

impl Exposure {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let (gain, offset) = (libm::exp2f(self.stops), self.offset);
        map_samples(image, false, cancel, |_, v| v * gain + offset)
    }
}

/// Brightness and contrast on sRGB-encoded values, with GIMP's formulas: brightness compresses
/// towards black or white (`v·(1+b)` below zero, `v + (1−v)·b` above), then contrast turns the
/// line around encoded mid-gray with slope `tan((c+1)·π/4)`. The result clips to `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BrightnessContrast {
    /// `-1..=1`.
    pub brightness: f32,
    /// `-1` flattens to mid-gray, `0` leaves alone, towards `1` becomes a threshold.
    pub contrast: f32,
}

impl BrightnessContrast {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// The change to one encoded value.
    pub fn map(&self, v: f32) -> f32 {
        let b = self.brightness.clamp(-1.0, 1.0);
        let slant = libm::tanf((self.contrast.clamp(-1.0, 0.995) + 1.0) * FRAC_PI_4);
        let v = if b < 0.0 { v * (1.0 + b) } else { v + (1.0 - v) * b };
        ((v - 0.5) * slant + 0.5).clamp(0.0, 1.0)
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let lut = Lut1::new(Encoding::Srgb, |v| self.map(v));
        map_samples(image, false, cancel, |_, v| lut.apply(v))
    }
}

/// A power curve `v^(1/gamma)` on encoded values: above 1 lifts the midtones, below 1 darkens them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gamma {
    pub gamma: f32,
    pub encoding: Encoding,
}

impl Default for Gamma {
    fn default() -> Self {
        Self {
            gamma: 1.0,
            encoding: Encoding::Srgb,
        }
    }
}

impl Gamma {
    pub fn is_identity(&self) -> bool {
        Self {
            encoding: self.encoding,
            ..Self::default()
        } == *self
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let exponent = 1.0 / self.gamma.max(1e-3);
        let lut = Lut1::new(self.encoding, |v| libm::powf(v, exponent));
        map_samples(image, false, cancel, |_, v| lut.apply(v))
    }
}

/// Which colour channels an adjustment changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Channels {
    #[default]
    All,
    Red,
    Green,
    Blue,
}

impl Channels {
    pub const ALL: [Channels; 4] = [Channels::All, Channels::Red, Channels::Green, Channels::Blue];

    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "rgb",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Whether channel `c` (0 red, 1 green, 2 blue) changes.
    pub fn includes(self, c: usize) -> bool {
        match self {
            Self::All => true,
            Self::Red => c == 0,
            Self::Green => c == 1,
            Self::Blue => c == 2,
        }
    }
}

/// Levels as in Photoshop: input black and white points stretch to the output ones, with a
/// midtone gamma between. Works on encoded values (sRGB by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub in_black: f32,
    pub in_white: f32,
    /// Above 1 lifts the midtones.
    pub gamma: f32,
    pub out_black: f32,
    pub out_white: f32,
}

impl Levels {
    pub const IDENTITY: Levels = Levels {
        in_black: 0.0,
        in_white: 1.0,
        gamma: 1.0,
        out_black: 0.0,
        out_white: 1.0,
    };

    /// Stretches `black..=white` to `0..=1`.
    pub fn stretch(black: f32, white: f32) -> Self {
        Self {
            in_black: black,
            in_white: white,
            ..Self::IDENTITY
        }
    }

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// The change to one encoded value. Input points closer than `1e-6` make a threshold.
    pub fn map(&self, v: f32) -> f32 {
        let span = self.in_white - self.in_black;
        let t = if span.abs() > 1e-6 {
            ((v - self.in_black) / span).clamp(0.0, 1.0)
        } else if v >= self.in_black {
            1.0
        } else {
            0.0
        };
        let t = libm::powf(t, 1.0 / self.gamma.max(1e-3));
        self.out_black + (self.out_white - self.out_black) * t
    }

    pub fn apply(
        &self,
        image: &Image,
        channels: Channels,
        encoding: Encoding,
        cancel: &CancelToken,
    ) -> Result<Image, Cancelled> {
        let lut = Lut1::new(encoding, |v| self.map(v));
        let rgb = channels != Channels::All;
        map_samples(
            image,
            rgb,
            cancel,
            |c, v| if channels.includes(c) { lut.apply(v) } else { v },
        )
    }
}

impl Default for Levels {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// `1 − v` on encoded values (sRGB by default, as editors invert), clamped to `0..=1` first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Invert {
    pub encoding: Encoding,
}

impl Invert {
    /// Uses the exact transfer curve both ways, so inverting twice gives back the input to float
    /// precision.
    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        match self.encoding {
            Encoding::Srgb => map_samples(image, false, cancel, |_, v| {
                srgb_to_linear(1.0 - linear_to_srgb(v.clamp(0.0, 1.0)))
            }),
            Encoding::Linear => map_samples(image, false, cancel, |_, v| 1.0 - v.clamp(0.0, 1.0)),
        }
    }
}

/// Rounds encoded values to `levels` evenly spaced steps (GIMP's rounding), so the result holds
/// exactly `levels` values per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Posterize {
    /// `2..=256`.
    pub levels: u32,
    pub encoding: Encoding,
}

impl Posterize {
    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let steps = self.levels.clamp(2, 256) - 1;
        let values: Vec<f32> = (0..=steps)
            .map(|i| self.encoding.decode(i as f32 / steps as f32))
            .collect();
        let encoding = self.encoding;
        map_samples(image, false, cancel, |_, v| {
            let e = encoding.encode(v).clamp(0.0, 1.0);
            values[(e * steps as f32 + 0.5) as usize]
        })
    }
}

/// Each output channel as a weighted sum of the input channels plus a constant, on encoded values
/// as in Photoshop (or linear light, which mixes light physically). Results may leave `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelMixer {
    /// For red, green and blue output: weights of red, green and blue input, then a constant.
    pub rows: [[f32; 4]; 3],
    /// One gray output from the red row.
    pub monochrome: bool,
    pub encoding: Encoding,
}

impl ChannelMixer {
    pub const IDENTITY: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

    pub fn is_identity(&self) -> bool {
        !self.monochrome && self.rows == Self::IDENTITY
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let (rows, encoding) = (self.rows, self.encoding);
        let mix = move |row: [f32; 4], e: [f32; 3]| row[0] * e[0] + row[1] * e[1] + row[2] * e[2] + row[3];
        if self.monochrome {
            return map_to_gray(image, cancel, move |rgb| {
                encoding.decode(mix(rows[0], rgb.map(|v| encoding.encode(v))))
            });
        }
        map_rgb(image, cancel, move |rgb| {
            let e = rgb.map(|v| encoding.encode(v));
            rows.map(|row| encoding.decode(mix(row, e)))
        })
    }
}

/// White balance by chromatic adaptation in linear light: the scene's light is taken to have the
/// colour of a black body at `temperature` kelvin, shifted along green–magenta by `tint`, and the
/// image is adapted from that white to D65 with the Bradford transform (Lam 1985) in CIE XYZ.
/// Lower temperatures cool the image (they correct warm light), higher warm it; positive tint adds
/// magenta, negative green, as in Lightroom. 6500 K and tint 0 change nothing.
///
/// The black-body chromaticity comes from Kim et al. (2002)'s cubic fit of the Planckian locus,
/// offset so 6500 K lands exactly on D65.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhiteBalance {
    /// Kelvin, `1667..=25000`.
    pub temperature: f32,
    /// `-1..=1`; 1 is a shift of 0.025 Δuv (CIE 1960) away from green.
    pub tint: f32,
}

impl Default for WhiteBalance {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// Linear sRGB (D65) to CIE XYZ.
const RGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175_0],
    [0.019_333_9, 0.119_192_0, 0.950_304_1],
];

/// XYZ to sharpened cone responses (Lam 1985).
const BRADFORD: [[f64; 3]; 3] = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

type Mat3 = [[f64; 3]; 3];

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn apply3(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn invert3(m: &Mat3) -> Mat3 {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let c = |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [c(1, 1, 2, 2) / det, -c(0, 1, 2, 2) / det, c(0, 1, 1, 2) / det],
        [-c(1, 0, 2, 2) / det, c(0, 0, 2, 2) / det, -c(0, 0, 1, 2) / det],
        [c(1, 0, 2, 1) / det, -c(0, 0, 2, 1) / det, c(0, 0, 1, 1) / det],
    ]
}

/// CIE 1931 xy of a black body at `t` kelvin (Kim et al. 2002), valid 1667–25000 K.
fn planck_xy(t: f64) -> [f64; 2] {
    let t = t.clamp(1667.0, 25000.0);
    let (t1, t2, t3) = (1e3 / t, 1e6 / (t * t), 1e9 / (t * t * t));
    let x = if t <= 4000.0 {
        -0.266_123_9 * t3 - 0.234_358_9 * t2 + 0.877_695_6 * t1 + 0.179_910
    } else {
        -3.025_846_9 * t3 + 2.107_037_9 * t2 + 0.222_634_7 * t1 + 0.240_390
    };
    let y = if t <= 2222.0 {
        -1.106_381_4 * x * x * x - 1.348_110_20 * x * x + 2.185_558_32 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x * x * x - 1.374_185_93 * x * x + 2.091_370_15 * x - 0.167_488_67
    } else {
        3.081_758_0 * x * x * x - 5.873_386_70 * x * x + 3.751_129_97 * x - 0.370_014_83
    };
    [x, y]
}

fn xy_to_uv([x, y]: [f64; 2]) -> [f64; 2] {
    let d = -2.0 * x + 12.0 * y + 3.0;
    [4.0 * x / d, 6.0 * y / d]
}

fn uv_to_xyz([u, v]: [f64; 2]) -> [f64; 3] {
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

impl WhiteBalance {
    pub const NEUTRAL: WhiteBalance = WhiteBalance {
        temperature: 6500.0,
        tint: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::NEUTRAL
    }

    /// The linear-sRGB matrix that adapts the assumed scene white to D65, rows by output channel.
    pub fn matrix(&self) -> [[f32; 3]; 3] {
        let xyz_to_rgb = invert3(&RGB_TO_XYZ);
        let d65 = apply3(&RGB_TO_XYZ, [1.0; 3]);
        let d65_uv = xy_to_uv([d65[0] / (d65[0] + d65[1] + d65[2]), d65[1] / (d65[0] + d65[1] + d65[2])]);
        let t = f64::from(self.temperature);
        let at = |t: f64| xy_to_uv(planck_xy(t));
        let (here, neutral) = (at(t), at(f64::from(Self::NEUTRAL.temperature)));
        // The normal to the locus that points to green (higher v, positive Duv).
        let (a, b) = (at(t - 10.0), at(t + 10.0));
        let (du, dv) = (b[0] - a[0], b[1] - a[1]);
        let len = (du * du + dv * dv).sqrt().max(1e-12);
        let mut normal = [-dv / len, du / len];
        if normal[1] < 0.0 {
            normal = [-normal[0], -normal[1]];
        }
        let shift = 0.025 * f64::from(self.tint.clamp(-1.0, 1.0));
        let source = [
            d65_uv[0] + here[0] - neutral[0] + normal[0] * shift,
            d65_uv[1] + here[1] - neutral[1] + normal[1] * shift,
        ];
        let (cones_from, cones_to) = (apply3(&BRADFORD, uv_to_xyz(source)), apply3(&BRADFORD, d65));
        let scale: Mat3 =
            std::array::from_fn(|i| std::array::from_fn(|j| if i == j { cones_to[i] / cones_from[i] } else { 0.0 }));
        let m = mul(
            &xyz_to_rgb,
            &mul(&invert3(&BRADFORD), &mul(&scale, &mul(&BRADFORD, &RGB_TO_XYZ))),
        );
        m.map(|row| row.map(|v| v as f32))
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let m = self.matrix();
        map_rgb(image, cancel, move |[r, g, b]| {
            m.map(|row| row[0] * r + row[1] * g + row[2] * b)
        })
    }
}

/// How [`Grayscale`] turns a colour into a gray.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GrayMethod {
    /// Relative luminance (Rec. 709 weights) in linear light: the same light, physically.
    #[default]
    Luminance,
    /// Rec. 601 luma (0.299, 0.587, 0.114) on sRGB-encoded values: what most image tools call
    /// grayscale.
    Luma,
    /// OKLab lightness (Ottosson 2020): the same perceived lightness, so saturated blues stay
    /// lighter than their luminance says.
    Lightness,
    /// The mean of the sRGB-encoded channels.
    Average,
    /// HSL lightness, the middle of the brightest and darkest encoded channel.
    Midrange,
    /// HSV value, the brightest channel.
    Value,
    Red,
    Green,
    Blue,
}

impl GrayMethod {
    pub const ALL: [GrayMethod; 9] = [
        GrayMethod::Luminance,
        GrayMethod::Luma,
        GrayMethod::Lightness,
        GrayMethod::Average,
        GrayMethod::Midrange,
        GrayMethod::Value,
        GrayMethod::Red,
        GrayMethod::Green,
        GrayMethod::Blue,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Luminance => "luminance",
            Self::Luma => "luma",
            Self::Lightness => "lightness",
            Self::Average => "average",
            Self::Midrange => "midrange",
            Self::Value => "value",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// The gray of a linear-light colour, in linear light.
    pub fn gray(self, rgb: [f32; 3]) -> f32 {
        let encoded = || rgb.map(linear_to_srgb_fast);
        match self {
            Self::Luminance => luminance(rgb),
            Self::Luma => {
                let [r, g, b] = encoded();
                srgb_to_linear(0.299 * r + 0.587 * g + 0.114 * b)
            }
            Self::Lightness => {
                let l = linear_to_oklab(rgb)[0];
                l * l * l
            }
            Self::Average => {
                let [r, g, b] = encoded();
                srgb_to_linear((r + g + b) / 3.0)
            }
            Self::Midrange => {
                let [r, g, b] = encoded();
                srgb_to_linear((r.max(g).max(b) + r.min(g).min(b)) / 2.0)
            }
            Self::Value => rgb[0].max(rgb[1]).max(rgb[2]),
            Self::Red => rgb[0],
            Self::Green => rgb[1],
            Self::Blue => rgb[2],
        }
    }
}

/// Removes colour by a [`GrayMethod`], all the way (a gray image) or by `amount`, mixing in linear
/// light. A gray image is already gray and passes through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grayscale {
    pub method: GrayMethod,
    /// `0..=1`.
    pub amount: f32,
}

impl Default for Grayscale {
    fn default() -> Self {
        Self {
            method: GrayMethod::Luminance,
            amount: 1.0,
        }
    }
}

impl Grayscale {
    /// Whether this leaves `image` as it is.
    pub fn is_identity_for(&self, image: &Image) -> bool {
        self.amount <= 0.0 || image.color_planes().len() == 1
    }

    pub fn apply(&self, image: &Image, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let (method, amount) = (self.method, self.amount.clamp(0.0, 1.0));
        if amount >= 1.0 {
            return map_to_gray(image, cancel, move |rgb| method.gray(rgb));
        }
        map_rgb(image, cancel, move |rgb| {
            let g = method.gray(rgb);
            rgb.map(|v| v + (g - v) * amount)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Plane, Transfer};

    fn rgb(colors: &[[f32; 3]]) -> Image {
        let n = colors.len() as u32;
        let planes = (0..3)
            .map(|c| Plane::from_fn(n, 1, |x, _| colors[x as usize][c]))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn pixel(image: &Image, x: u32) -> [f32; 3] {
        let p = crate::rgb_planes(image);
        [p[0].get(x, 0), p[1].get(x, 0), p[2].get(x, 0)]
    }

    fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
    }

    const SAMPLES: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [0.2, 0.5, 0.05], [0.9, 0.1, 0.4], [1.0, 1.0, 1.0]];

    #[test]
    fn exposure_doubles_light_per_stop() {
        let image = rgb(&SAMPLES);
        let out = Exposure {
            stops: 1.0,
            offset: 0.0,
        }
        .apply(&image, &CancelToken::never())
        .unwrap();
        assert!(close(pixel(&out, 1), [0.4, 1.0, 0.1], 1e-6));
        assert!(Exposure::default().is_identity());
    }

    #[test]
    fn brightness_contrast_formulas() {
        let bc = BrightnessContrast {
            brightness: 0.5,
            contrast: 0.0,
        };
        assert!((bc.map(0.0) - 0.5).abs() < 1e-6 && (bc.map(1.0) - 1.0).abs() < 1e-6);
        let flat = BrightnessContrast {
            brightness: 0.0,
            contrast: -1.0,
        };
        assert!((flat.map(0.1) - 0.5).abs() < 1e-6);
        let steep = BrightnessContrast {
            brightness: 0.0,
            contrast: 0.5,
        };
        assert!(steep.map(0.6) > 0.6 && steep.map(0.4) < 0.4);
        assert!((BrightnessContrast::default().map(0.3) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn levels_known_points() {
        let levels = Levels {
            in_black: 0.2,
            in_white: 0.6,
            gamma: 1.0,
            out_black: 0.1,
            out_white: 0.9,
        };
        assert!((levels.map(0.4) - 0.5).abs() < 1e-6);
        assert!((levels.map(0.0) - 0.1).abs() < 1e-6 && (levels.map(1.0) - 0.9).abs() < 1e-6);
        let lift = Levels {
            gamma: 2.0,
            ..Levels::IDENTITY
        };
        assert!((lift.map(0.25) - 0.5).abs() < 1e-6);
        // In encoded values: encoded 0.5 is linear 0.214, and with white at 0.5 it becomes white.
        let image = rgb(&[[srgb_to_linear(0.5); 3]]);
        let out = Levels::stretch(0.0, 0.5)
            .apply(&image, Channels::All, Encoding::Srgb, &CancelToken::never())
            .unwrap();
        assert!(close(pixel(&out, 0), [1.0; 3], 1e-4), "{:?}", pixel(&out, 0));
        let red = Levels::stretch(0.0, 0.5)
            .apply(&image, Channels::Red, Encoding::Srgb, &CancelToken::never())
            .unwrap();
        assert!((pixel(&red, 0)[0] - 1.0).abs() < 1e-4 && (pixel(&red, 0)[1] - srgb_to_linear(0.5)).abs() < 1e-7);
    }

    #[test]
    fn invert_twice_is_the_identity() {
        let image = rgb(&SAMPLES);
        for encoding in Encoding::ALL {
            let invert = Invert { encoding };
            let once = invert.apply(&image, &CancelToken::never()).unwrap();
            assert!(close(pixel(&once, 0), [1.0; 3], 1e-6));
            let twice = invert.apply(&once, &CancelToken::never()).unwrap();
            for (x, want) in SAMPLES.iter().enumerate() {
                assert!(close(pixel(&twice, x as u32), *want, 1e-5), "{encoding:?}");
            }
        }
    }

    #[test]
    fn posterize_keeps_n_values() {
        let ramp = Image::new(
            Layout::Gray,
            Transfer::Linear,
            vec![Plane::from_fn(1000, 1, |x, _| x as f32 / 999.0)],
        )
        .unwrap();
        let out = Posterize {
            levels: 4,
            encoding: Encoding::Srgb,
        }
        .apply(&ramp, &CancelToken::never())
        .unwrap();
        let mut values: Vec<u32> = out.planes()[0].as_slice().iter().map(|v| v.to_bits()).collect();
        values.sort_unstable();
        values.dedup();
        assert_eq!(values.len(), 4);
        assert_eq!(out.layout(), Layout::Gray);
    }

    #[test]
    fn channel_mixer_swaps_and_goes_gray() {
        let image = rgb(&SAMPLES);
        let swap = ChannelMixer {
            rows: [[0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]],
            monochrome: false,
            encoding: Encoding::Srgb,
        };
        let out = swap.apply(&image, &CancelToken::never()).unwrap();
        assert!(close(pixel(&out, 2), [0.4, 0.1, 0.9], 1e-4));
        let mono = ChannelMixer {
            monochrome: true,
            rows: [[0.0, 1.0, 0.0, 0.0]; 3],
            encoding: Encoding::Linear,
        };
        let gray = mono.apply(&image, &CancelToken::never()).unwrap();
        assert_eq!(gray.layout(), Layout::Gray);
        assert!((gray.planes()[0].get(1, 0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn white_balance_neutral_is_identity_and_temperature_moves_blue() {
        let m = WhiteBalance::NEUTRAL.matrix();
        for (i, row) in m.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                let want = if i == j { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-5, "{m:?}");
            }
        }
        let gray = rgb(&[[0.2; 3]]);
        let cool = WhiteBalance {
            temperature: 3200.0,
            tint: 0.0,
        }
        .apply(&gray, &CancelToken::never())
        .unwrap();
        let [r, _, b] = pixel(&cool, 0);
        assert!(b > r * 1.3, "{r} {b}");
        let warm = WhiteBalance {
            temperature: 10000.0,
            tint: 0.0,
        }
        .apply(&gray, &CancelToken::never())
        .unwrap();
        let [r, _, b] = pixel(&warm, 0);
        assert!(r > b, "{r} {b}");
        let magenta = WhiteBalance {
            temperature: 6500.0,
            tint: 1.0,
        }
        .apply(&gray, &CancelToken::never())
        .unwrap();
        let [r, g, b] = pixel(&magenta, 0);
        assert!(g < r && g < b, "{r} {g} {b}");
    }

    #[test]
    fn gray_methods_agree_on_grays() {
        for method in GrayMethod::ALL {
            assert_eq!(GrayMethod::from_name(method.name()), Some(method));
            let g = method.gray([0.3; 3]);
            assert!((g - 0.3).abs() < 1e-4, "{method:?} {g}");
        }
        // Blue is dark by luminance but lighter by OKLab lightness.
        let blue = [0.0, 0.0, 1.0];
        assert!(GrayMethod::Lightness.gray(blue) > GrayMethod::Luminance.gray(blue));
        let image = rgb(&SAMPLES);
        let half = Grayscale {
            method: GrayMethod::Luminance,
            amount: 0.5,
        }
        .apply(&image, &CancelToken::never())
        .unwrap();
        let y = luminance(SAMPLES[2]);
        assert!((pixel(&half, 2)[0] - (0.9 + y) / 2.0).abs() < 1e-6);
    }
}
