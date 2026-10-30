//! L1: tone and colour adjustments, 3D LUTs and histogram-based contrast on planar linear-light
//! images ([`dither_base::Image`]), plus the fixed tone stage of the classic recipe ([`Adjust`]).
//!
//! # Where each adjustment works
//!
//! Images arrive in linear light, but most tone controls are defined on encoded values: a levels
//! midpoint of 0.5 or a curve point at (0.25, 0.3) means what it looks like on screen only on
//! sRGB-encoded values. So each operation decodes and encodes where photo editors do:
//!
//! | Operation | Space | Why |
//! |---|---|---|
//! | [`Exposure`] | linear light | a stop doubles the light |
//! | [`WhiteBalance`] | linear light (Bradford adaptation in XYZ) | white balance scales cone responses |
//! | [`BrightnessContrast`] | sRGB-encoded | the GIMP formula, pivoting at encoded mid-gray |
//! | [`Gamma`], [`Levels`], [`Curves`], [`Invert`], [`Posterize`], [`ChannelMixer`] | sRGB-encoded by default, linear by choice ([`Encoding`]) | as Photoshop and GIMP on an sRGB document |
//! | [`HueSaturation`] | HSL of sRGB-encoded values | as Photoshop's Hue/Saturation and its hue ranges |
//! | [`Vibrance`] | OKLCh chroma | lifts dull colours without moving hue or lightness |
//! | [`Grayscale`] | per method (see [`GrayMethod`]) | luminance is linear, luma is encoded, lightness is OKLab |
//! | [`GradientMap`] | position from sRGB-encoded luminance; stops mixed in sRGB, linear or OKLab | a black-to-white map leaves grays alone |
//! | [`Cube`] (`.cube` 3D LUT) | sRGB-encoded input by default | most creative LUTs expect display-encoded values |
//! | [`AutoLevels`], [`Equalize`], [`Clahe`], [`otsu`] | sRGB-encoded luminance or channels | histograms as editors show them |
//!
//! Luminance-only changes (the luminance curve, equalization, CLAHE) scale the colour in linear
//! light, so chromaticity stays, and desaturate towards the new luminance only as far as needed to
//! stay within `0..=1` ([`set_luminance`]).
//!
//! # Statistics on a proxy
//!
//! Auto levels, equalization, CLAHE tile maps and Otsu measure their histograms on a proxy whose
//! long side is [`PROXY_SIDE`] (512) pixels, area-averaged in linear light (design §7.3). A preview
//! and an export of the same picture at different sizes therefore get the same maps, and applying
//! them at full size is a cheap per-pixel lookup. Images already that small are measured as they are.
//!
//! # Determinism
//!
//! Work runs in bands of rows through [`dither_base::par`], every sample independently, so the
//! thread count never changes a bit. Histograms count integers; transcendental functions come from
//! `libm`. Settings that change nothing ([`Levels::is_identity`] and friends) let callers pass the
//! input through untouched.

mod adjust;
mod color;
mod cube;
mod curve;
mod encoding;
mod gradient;
mod histogram;
mod pixel;
mod point;

pub use adjust::{Adjust, adjust, apply, levels, percentiles};
pub use color::{HueRange, HueSaturation, Vibrance, hsl_to_rgb, rgb_to_hsl};
pub use cube::{Cube, CubeError, CubeOptions, LutInterpolation, Table1, Table3};
pub use curve::{Curve, Curves};
pub use encoding::Encoding;
pub use gradient::{GradientMap, GradientSpace};
pub use histogram::{
    AutoLevels, Clahe, ClaheMaps, Equalize, EqualizeMode, Histogram, PROXY_SIDE, channel_proxies, otsu, otsu_samples,
    otsu_threshold, proxy, proxy_size, tone_proxy,
};
pub use pixel::{mix, rgb_planes, set_luminance};
pub use point::{
    BrightnessContrast, ChannelMixer, Channels, Exposure, Gamma, GrayMethod, Grayscale, Invert, Levels, Posterize,
    WhiteBalance,
};
