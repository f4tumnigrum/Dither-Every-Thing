use std::io::Cursor;

use dither_base::{Image, Layout, Plane, Transfer};
use dither_color::transfer::{decode_u8, decode_u16};
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

pub use crate::icc::ColorManagement;
use crate::icc::IccTransform;
use crate::{Error, ToneMap};

/// The longest side a decoded image may have.
pub const MAX_SIDE: u32 = 32_768;
/// The most memory a decoder may hold at once.
pub(crate) const MAX_ALLOC: u64 = 4 << 30;

/// A decoded image in linear light, upright.
#[derive(Debug)]
pub struct Decoded {
    pub image: Image,
    pub format: &'static str,
    /// Bits per sample in the file.
    pub bits: u8,
    /// The embedded ICC profile, whether or not it was applied (see `color`).
    pub icc: Option<Vec<u8>>,
    /// What was done with the profile.
    pub color: ColorManagement,
    /// The tone mapping applied to a high-dynamic-range file, `None` for others.
    pub tone_map: Option<ToneMap>,
}

/// How [`decode_with`] reads a file.
#[derive(Debug, Clone)]
pub struct DecodeOptions {
    /// Convert from an embedded ICC profile to linear sRGB (`Settings::color_management`).
    pub color_management: bool,
    /// How EXR, Radiance HDR and 32-bit PSD files come into `0..=1`.
    pub tone_map: ToneMap,
    /// Exposure in stops, applied to high-dynamic-range files before tone mapping.
    pub exposure: f32,
    /// How SVG files are rasterized.
    pub svg: SvgOptions,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            color_management: true,
            tone_map: ToneMap::default(),
            exposure: 0.0,
            svg: SvgOptions::default(),
        }
    }
}

/// How an SVG file becomes pixels.
#[derive(Debug, Clone)]
pub struct SvgOptions {
    /// Multiplies the size the file declares.
    pub scale: f32,
    /// Fit inside this size instead, keeping the aspect ratio.
    pub fit: Option<(u32, u32)>,
    /// For units such as `mm` and `pt`.
    pub dpi: f32,
    /// Fonts for `<text>`; without them text is left out.
    pub fonts: Option<crate::FontIndex>,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            fit: None,
            dpi: 96.0,
            fonts: None,
        }
    }
}

/// Decodes PNG, JPEG, GIF (first frame), WebP, TIFF, BMP, ICO, QOI, TGA or PNM into linear light,
/// applying the EXIF orientation. Gray files give one plane; alpha stays straight, and is dropped
/// when it is opaque everywhere, as canvases and many exports write it, so renders skip compositing.
///
/// As it always has, this reads samples as sRGB, ignoring embedded profiles, and passes float
/// samples through unmapped. [`decode_with`] applies profiles and tone maps; both also read EXR,
/// Radiance HDR, PSD, SVG and XBM.
pub fn decode(bytes: &[u8]) -> Result<Decoded, Error> {
    decode_with(
        bytes,
        &DecodeOptions {
            color_management: false,
            tone_map: ToneMap::None,
            ..DecodeOptions::default()
        },
    )
}

/// The limits every decoder runs with.
pub(crate) fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    limits
}

/// Decodes any format this crate reads; see [`decode`]. High-dynamic-range files are tone mapped
/// as `options` say, and embedded ICC profiles converted to linear sRGB when asked.
pub fn decode_with(bytes: &[u8], options: &DecodeOptions) -> Result<Decoded, Error> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?;
    let Some(format) = reader.format() else {
        return decode_other(bytes, options);
    };
    reader.limits(limits());
    let mut decoder = reader.into_decoder()?;
    let icc = decoder.icc_profile()?;
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    let name = format_name(format);
    finish(picture, icc, name, options)
}

pub(crate) fn format_name(format: ImageFormat) -> &'static str {
    format.extensions_str().first().copied().unwrap_or("image")
}

/// Formats `image` cannot tell from their first bytes: PSD, XBM, SVG and TGA.
fn decode_other(bytes: &[u8], options: &DecodeOptions) -> Result<Decoded, Error> {
    if bytes.starts_with(b"8BPS") {
        let (picture, icc, depth) = crate::psd::decode_psd(bytes)?;
        let mut decoded = finish(picture, icc, "psd", options)?;
        decoded.bits = depth;
        return Ok(decoded);
    }
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let start = text.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0);
    let text = &text[start..];
    if text.starts_with(b"#define") {
        let bits = crate::xbm::decode_xbm(text)?;
        let plane = Plane::from_fn(
            bits.width(),
            bits.height(),
            |x, y| if bits.get(x, y) { 0.0 } else { 1.0 },
        );
        return Ok(Decoded {
            image: Image::new(Layout::Gray, Transfer::Linear, vec![plane])?,
            format: "xbm",
            bits: 1,
            icc: None,
            color: ColorManagement::Untagged,
            tone_map: None,
        });
    }
    #[cfg(feature = "svg")]
    if crate::svg::looks_like_svg(text) {
        return crate::svg::rasterize_svg(bytes, &options.svg);
    }
    if looks_like_tga(bytes) {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Tga);
        reader.limits(limits());
        let mut decoder = reader.into_decoder()?;
        let icc = decoder.icc_profile()?;
        let picture = DynamicImage::from_decoder(decoder)?;
        return finish(picture, icc, "tga", options);
    }
    Err(Error::UnknownFormat)
}

/// Whether the bytes start with a plausible TGA header (Truevision, TGA 2.0, 1989), which has no
/// magic number: a known image type, a matching color map and pixel depth, and a nonzero size.
fn looks_like_tga(bytes: &[u8]) -> bool {
    let Some(h) = bytes.get(..18) else {
        return false;
    };
    let (map_type, image_type, depth) = (h[1], h[2], h[16]);
    let (width, height) = (u16::from_le_bytes([h[12], h[13]]), u16::from_le_bytes([h[14], h[15]]));
    let depth_ok = match image_type {
        1 | 9 => map_type == 1 && depth == 8,
        2 | 10 => map_type <= 1 && matches!(depth, 15 | 16 | 24 | 32),
        3 | 11 => map_type <= 1 && matches!(depth, 8 | 16),
        _ => false,
    };
    depth_ok && width > 0 && height > 0 && h[17] & 0xc0 == 0
}

/// How color planes are decoded: what [`color_for`] found.
pub(crate) struct ColorPlan {
    pub management: ColorManagement,
    transform: Option<IccTransform>,
}

/// Decides what to do with a profile for samples with `color_channels` color channels.
pub(crate) fn color_for(icc: Option<&[u8]>, color_channels: usize, options: &DecodeOptions) -> ColorPlan {
    let (management, transform) = match icc {
        None => (ColorManagement::Untagged, None),
        Some(_) if !options.color_management => (ColorManagement::Ignored, None),
        Some(profile) => match crate::icc::prepare(profile, color_channels) {
            Ok(None) => (ColorManagement::Srgb, None),
            Ok(Some(t)) => (
                ColorManagement::Converted {
                    description: t.description.clone(),
                },
                Some(t),
            ),
            Err(message) => (ColorManagement::Unsupported(message), None),
        },
    };
    ColorPlan { management, transform }
}

/// The layout for color samples, with or without alpha.
fn layout_of(color: ColorType) -> Layout {
    match (color.has_color(), color.has_alpha()) {
        (false, false) => Layout::Gray,
        (false, true) => Layout::GrayAlpha,
        (true, false) => Layout::Rgb,
        (true, true) => Layout::Rgba,
    }
}

/// Turns a decoded picture into linear light: float formats are tone mapped, others go through
/// the profile or the sRGB curve.
pub(crate) fn finish(
    picture: DynamicImage,
    icc: Option<Vec<u8>>,
    format: &'static str,
    options: &DecodeOptions,
) -> Result<Decoded, Error> {
    let color = picture.color();
    let layout = layout_of(color);
    let bits = (color.bits_per_pixel() / u16::from(color.channel_count())) as u8;
    if matches!(color, ColorType::Rgb32F | ColorType::Rgba32F) {
        let mut image = planes(&picture.into_rgba32f(), layout, |v| v)?;
        options.tone_map.apply(&mut image, options.exposure);
        return Ok(Decoded {
            image,
            format,
            bits,
            icc,
            color: ColorManagement::Linear,
            tone_map: Some(options.tone_map),
        });
    }
    let plan = color_for(icc.as_deref(), layout.color_channels(), options);
    let image = to_linear(picture, layout, bits, &plan)?;
    Ok(Decoded {
        image,
        format,
        bits,
        icc,
        color: plan.management,
        tone_map: None,
    })
}

/// Integer samples to linear light under `plan`.
pub(crate) fn to_linear(picture: DynamicImage, layout: Layout, bits: u8, plan: &ColorPlan) -> Result<Image, Error> {
    match (&plan.transform, bits > 8) {
        (Some(t), true) => planes_icc(&picture.into_rgba16(), layout, t),
        (Some(t), false) => planes_icc(&picture.into_rgba8(), layout, t),
        (None, true) => planes(&picture.into_rgba16(), layout, decode_u16),
        (None, false) => planes(&picture.into_rgba8(), layout, decode_u8),
    }
}

/// The layout to keep: alpha only where some pixel is translucent.
fn kept_layout<S: image::Primitive>(samples: &[S], layout: Layout, color_channels: usize) -> Layout {
    let translucent = layout.has_alpha() && samples.as_chunks::<4>().0.iter().any(|p| p[3] < S::DEFAULT_MAX_VALUE);
    match (color_channels, translucent) {
        (1, false) => Layout::Gray,
        (1, true) => Layout::GrayAlpha,
        (_, false) => Layout::Rgb,
        (_, true) => Layout::Rgba,
    }
}

/// Splits RGBA samples into the planes `layout` needs, decoding color but not alpha, and leaving
/// out alpha that is opaque everywhere.
fn planes<S, P>(rgba: &image::ImageBuffer<P, Vec<S>>, layout: Layout, decode: impl Fn(S) -> f32) -> Result<Image, Error>
where
    S: image::Primitive + Into<f32>,
    P: image::Pixel<Subpixel = S>,
{
    let (width, height) = rgba.dimensions();
    let samples: &[S] = rgba.as_raw();
    let max: f32 = S::DEFAULT_MAX_VALUE.into();
    let layout = kept_layout(samples, layout, layout.color_channels());
    let channel = |c: usize, linear: bool| -> Result<Plane<f32>, Error> {
        let data = samples
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| if linear { decode(p[c]) } else { p[c].into() / max })
            .collect();
        Ok(Plane::from_vec(width, height, data)?)
    };
    let mut out = Vec::with_capacity(layout.channels());
    if layout.color_channels() == 1 {
        out.push(channel(0, true)?);
    } else {
        for c in 0..3 {
            out.push(channel(c, true)?);
        }
    }
    if layout.has_alpha() {
        out.push(channel(3, false)?);
    }
    Ok(Image::new(layout, Transfer::Linear, out)?)
}

/// Like [`planes`], with color converted through an ICC profile.
fn planes_icc<S, P>(
    rgba: &image::ImageBuffer<P, Vec<S>>,
    layout: Layout,
    transform: &IccTransform,
) -> Result<Image, Error>
where
    S: image::Primitive + Into<u16>,
    P: image::Pixel<Subpixel = S>,
{
    let (width, height) = rgba.dimensions();
    let samples: &[S] = rgba.as_raw();
    let max: u16 = S::DEFAULT_MAX_VALUE.into();
    let gray_in = layout.color_channels() == 1;
    let channels_in = if gray_in { 1 } else { 3 };
    let out_channels = if transform.gray() { 1 } else { 3 };
    let layout = kept_layout(samples, layout, out_channels);
    let pixels = samples.as_chunks::<4>().0;
    let codes: Vec<u16> = pixels
        .iter()
        .flat_map(|p| p[..channels_in].iter().map(|&v| v.into()))
        .collect();
    let converted = transform.convert(&codes, channels_in, max).map_err(Error::Invalid)?;
    drop(codes);
    let mut out = Vec::with_capacity(layout.channels());
    for c in 0..out_channels {
        let data = converted.iter().skip(c).step_by(out_channels).copied().collect();
        out.push(Plane::from_vec(width, height, data)?);
    }
    if layout.has_alpha() {
        let data = pixels
            .iter()
            .map(|p| f32::from(Into::<u16>::into(p[3])) / f32::from(max))
            .collect();
        out.push(Plane::from_vec(width, height, data)?);
    }
    Ok(Image::new(layout, Transfer::Linear, out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png_with_alpha(alpha: impl Fn(u32) -> u8) -> Vec<u8> {
        let picture = RgbaImage::from_fn(4, 2, |x, _| Rgba([200, 100, 50, alpha(x)]));
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(picture)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn opaque_alpha_is_dropped() {
        let opaque = decode(&png_with_alpha(|_| 255)).unwrap().image;
        assert_eq!(opaque.layout(), Layout::Rgb);
        let translucent = decode(&png_with_alpha(|x| if x == 3 { 254 } else { 255 }))
            .unwrap()
            .image;
        assert_eq!(translucent.layout(), Layout::Rgba);
        assert_eq!(translucent.alpha().unwrap().get(3, 1), 254.0 / 255.0);
        assert_eq!(opaque.planes()[..3], translucent.planes()[..3]);
    }
}
