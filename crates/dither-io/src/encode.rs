//! Choosing an encoder by format, and the options they share.

use crate::raster::{Frame, Picture};
use crate::tiff::TiffCompression;
use crate::{Encoded, Error, GifPalette, PnmKind};

/// The still formats this crate writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Png,
    Gif,
    Webp,
    Tiff,
    Bmp,
    Pbm,
    Pgm,
    Ppm,
    Xbm,
    Qoi,
    Tga,
    Ico,
    /// For thumbnails only: see [`crate::Warning::LossyJpeg`].
    Jpeg,
}

impl Format {
    pub const ALL: [Format; 13] = [
        Self::Png,
        Self::Gif,
        Self::Webp,
        Self::Tiff,
        Self::Bmp,
        Self::Pbm,
        Self::Pgm,
        Self::Ppm,
        Self::Xbm,
        Self::Qoi,
        Self::Tga,
        Self::Ico,
        Self::Jpeg,
    ];

    /// The usual file extension, without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Tiff => "tif",
            Self::Bmp => "bmp",
            Self::Pbm => "pbm",
            Self::Pgm => "pgm",
            Self::Ppm => "ppm",
            Self::Xbm => "xbm",
            Self::Qoi => "qoi",
            Self::Tga => "tga",
            Self::Ico => "ico",
            Self::Jpeg => "jpg",
        }
    }

    /// From a file extension in any case, with or without the dot.
    pub fn from_extension(extension: &str) -> Option<Self> {
        let e = extension.trim_start_matches('.').to_ascii_lowercase();
        Some(match e.as_str() {
            "png" | "apng" => Self::Png,
            "gif" => Self::Gif,
            "webp" => Self::Webp,
            "tif" | "tiff" => Self::Tiff,
            "bmp" | "dib" => Self::Bmp,
            "pbm" => Self::Pbm,
            "pgm" => Self::Pgm,
            "ppm" => Self::Ppm,
            "xbm" => Self::Xbm,
            "qoi" => Self::Qoi,
            "tga" => Self::Tga,
            "ico" => Self::Ico,
            "jpg" | "jpeg" => Self::Jpeg,
            _ => return None,
        })
    }

    /// Whether the format stores the pattern exactly (everything but JPEG).
    pub const fn is_lossless(self) -> bool {
        !matches!(self, Self::Jpeg)
    }
}

/// Options for still encoders. Each format reads the ones it has a use for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncodeOptions {
    /// Each pixel becomes a `scale`×`scale` block, so dithered pixels stay crisp when shown large.
    pub scale: u32,
    /// Images at 16 bits a sample (PNG, TIFF, PGM, PPM); others round to 8 and warn.
    pub sixteen: bool,
    /// The palette index of indexed pictures to store as transparent (PNG, GIF).
    pub transparent: Option<u8>,
    /// Run oxipng over PNG output (needs the `oxipng` feature).
    pub optimize: bool,
    /// Resolution written into TIFF and BMP headers, for print and laser work.
    pub dpi: Option<f32>,
    pub tiff_compression: TiffCompression,
    /// Convert colors to CMYK for TIFF (`K = 1 − max(R, G, B)`), for print workflows without a
    /// profile. Separations proper come from [`crate::encode_tiff_plates`].
    pub cmyk: bool,
    /// JPEG quality, 1 to 100.
    pub quality: u8,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            scale: 1,
            sixteen: false,
            transparent: None,
            optimize: false,
            dpi: None,
            tiff_compression: TiffCompression::Deflate,
            cmyk: false,
            quality: 85,
        }
    }
}

impl EncodeOptions {
    pub fn scaled(scale: u32) -> Self {
        Self {
            scale,
            ..Self::default()
        }
    }
}

/// Options for animations (GIF, APNG, WebP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimOptions {
    pub scale: u32,
    /// How many times the animation plays; 0 is forever.
    pub loops: u16,
    /// Store only the rectangle that changed since the previous frame, and merge repeated frames.
    pub optimize: bool,
    /// GIF only: one palette for all frames, or one per frame.
    pub palette: GifPalette,
    /// The palette index of indexed frames to store as transparent.
    pub transparent: Option<u8>,
}

impl Default for AnimOptions {
    fn default() -> Self {
        Self {
            scale: 1,
            loops: 0,
            optimize: true,
            palette: GifPalette::Auto,
            transparent: None,
        }
    }
}

/// Encodes a still picture in `format`.
pub fn encode(picture: Picture<'_>, format: Format, options: &EncodeOptions) -> Result<Encoded, Error> {
    match format {
        Format::Png => crate::png::encode_png_with(picture, options),
        Format::Gif => crate::gif::encode_gif(
            &[Frame::new(picture, dither_graph::Rational::ZERO)],
            &AnimOptions {
                scale: options.scale,
                loops: 1,
                optimize: false,
                palette: GifPalette::Global,
                transparent: options.transparent,
            },
        ),
        Format::Webp => crate::webp::encode_webp(picture, options),
        Format::Tiff => crate::tiff::encode_tiff(picture, options),
        Format::Bmp => crate::bmp::encode_bmp(picture, options),
        Format::Pbm => crate::pnm::encode_pnm(picture, PnmKind::Pbm, options),
        Format::Pgm => crate::pnm::encode_pnm(picture, PnmKind::Pgm, options),
        Format::Ppm => crate::pnm::encode_pnm(picture, PnmKind::Ppm, options),
        Format::Xbm => crate::xbm::encode_xbm(picture, "image", options),
        Format::Qoi => crate::simple::encode_qoi(picture, options),
        Format::Tga => crate::simple::encode_tga(picture, options),
        Format::Ico => crate::simple::encode_ico(picture, options),
        Format::Jpeg => crate::simple::encode_jpeg_thumbnail(picture, u32::MAX, options),
    }
}

/// Encodes an animation as GIF, APNG (`Format::Png`) or WebP.
pub fn encode_animation(frames: &[Frame<'_>], format: Format, options: &AnimOptions) -> Result<Encoded, Error> {
    match format {
        Format::Gif => crate::gif::encode_gif(frames, options),
        Format::Png => crate::png::encode_apng(frames, options),
        Format::Webp => crate::webp::encode_webp_animation(frames, options),
        other => Err(Error::Unsupported(format!(
            "{} files are not animated",
            other.extension()
        ))),
    }
}

/// Encodes frames as numbered stills, named by `pattern` from frame `first` on.
pub fn encode_sequence(
    pictures: &[Picture<'_>],
    pattern: &crate::SequencePattern,
    first: u32,
    format: Format,
    options: &EncodeOptions,
) -> Result<Vec<(String, Encoded)>, Error> {
    pictures
        .iter()
        .enumerate()
        .map(|(i, p)| Ok((pattern.name(first + i as u32), encode(*p, format, options)?)))
        .collect()
}
