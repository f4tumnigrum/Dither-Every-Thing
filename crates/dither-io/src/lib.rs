//! L3: reading and writing image files, project files and fonts.
//!
//! Decoders and encoders work on bytes, not paths, so they also run on the Web. What touches the
//! filesystem (atomic saves, the autosave journal, relinking, sequences on disk, system fonts) is
//! behind the default `native` feature.

mod bmp;
mod decode;
mod encode;
mod fonts;
mod frames;
mod gif;
mod hdr;
mod icc;
mod palette;
mod png;
mod pnm;
pub mod project;
mod psd;
mod raster;
mod sequence;
mod simple;
#[cfg(feature = "svg")]
mod svg;
mod tiff;
mod webp;
mod xbm;

pub use bmp::encode_bmp;
pub use decode::{ColorManagement, DecodeOptions, Decoded, MAX_SIDE, SvgOptions, decode, decode_with};
pub use encode::{AnimOptions, EncodeOptions, Format, encode, encode_animation, encode_sequence};
pub use fonts::{FaceInfo, FontFace, FontFamily, FontIndex, FontStyle};
pub use frames::{Animation, DecodedFrame, MAX_FRAMES, decode_frames, is_animated};
pub use gif::{GifOptions, GifPalette, encode_gif};
pub use hdr::ToneMap;
pub use palette::palette_from_image;
pub use png::{encode_apng, encode_png, encode_png_with};
pub use pnm::{PnmKind, encode_pnm};
pub use raster::{Frame, Picture};
pub use sequence::{SequencePattern, decode_sequence};
#[cfg(feature = "native")]
pub use sequence::{find_sequence, read_sequence, write_sequence};
pub use simple::{encode_ico, encode_jpeg_thumbnail, encode_qoi, encode_tga, thumbnail};
#[cfg(feature = "svg")]
pub use svg::rasterize_svg;
pub use tiff::{Plate, TiffCompression, TiffOptions, encode_tiff, encode_tiff_plates};
pub use webp::{encode_webp, encode_webp_animation};
pub use xbm::{decode_xbm, encode_xbm};

/// Something an encoder did that the caller may want to tell the user about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Warning {
    /// JPEG smears the fine, high-contrast patterns dithering makes; it is for thumbnails only.
    LossyJpeg,
    /// The format has no alpha, so transparency was dropped.
    AlphaDropped,
    /// A two-level format stores ink and paper only: the darker color became black and the
    /// lighter white.
    ColorsReplaced,
    /// Frames had palettes that did not fit one shared palette, so they were stored in true color.
    Truecolor,
    /// The format holds 8 bits a sample; 16-bit samples were rounded.
    Reduced16To8,
    /// Frame delays were rounded to what the format can store.
    DelayRounded,
    /// Optimisation was asked for but this build has no optimiser (the `oxipng` feature).
    NotOptimized,
}

impl Warning {
    /// A sentence for the user.
    pub fn message(self) -> &'static str {
        match self {
            Self::LossyJpeg => "JPEG breaks up dithered patterns; use it for previews, not results",
            Self::AlphaDropped => "this format has no transparency; it was dropped",
            Self::ColorsReplaced => "this format is black and white; the two colors became black and white",
            Self::Truecolor => "the frames' palettes did not fit one palette, so frames are stored in full color",
            Self::Reduced16To8 => "this format holds 8 bits per channel; 16-bit values were rounded",
            Self::DelayRounded => "frame delays were rounded to what this format can store",
            Self::NotOptimized => "this build cannot optimise PNG files",
        }
    }
}

/// An encoded file and what the encoder had to change to write it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub warnings: Vec<Warning>,
}

impl Encoded {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            warnings: Vec::new(),
        }
    }

    pub(crate) fn warn(mut self, warning: Warning, when: bool) -> Self {
        if when && !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unrecognised image format")]
    UnknownFormat,
    #[error(transparent)]
    Image(#[from] image::ImageError),
    #[error(transparent)]
    Png(#[from] ::png::EncodingError),
    #[error("{width}×{height} is larger than {limit} pixels on a side")]
    TooLarge { width: u64, height: u64, limit: u32 },
    #[error(transparent)]
    Buffer(#[from] dither_base::Error),
    #[error("{0}")]
    Unsupported(String),
    #[error("malformed file: {0}")]
    Invalid(String),
    #[error("over a safety limit: {0}")]
    Limit(String),
    #[error("{0} colors do not fit a palette of 256; quantize first")]
    TooManyColors(usize),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Gif(#[from] ::gif::EncodingError),
    #[error(transparent)]
    Webp(#[from] image_webp::EncodingError),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Migrate(#[from] dither_graph::doc::MigrateError),
    #[error(transparent)]
    Palette(#[from] dither_color::PaletteError),
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_cross_threads() {
        fn check<T: Send + Sync + 'static>() {}
        check::<super::Error>();
        check::<super::Decoded>();
        check::<super::FontIndex>();
    }
}
