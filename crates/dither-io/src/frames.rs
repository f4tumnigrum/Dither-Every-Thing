//! The frames of animated GIF, APNG and WebP files, composited onto the canvas, for import as
//! sequences.

use std::io::Cursor;

use dither_base::{Image, Layout, Plane};
use dither_graph::Rational;
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::LoopCount;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use crate::decode::{ColorManagement, ColorPlan, MAX_ALLOC, color_for, limits, to_linear};
use crate::raster::check_size;
use crate::{DecodeOptions, Error};

/// The most frames an animation may have.
pub const MAX_FRAMES: usize = 100_000;

/// One frame, the whole canvas.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub image: Image,
    /// How long it shows, in seconds.
    pub delay: Rational,
}

/// An animation's frames.
#[derive(Debug, Clone)]
pub struct Animation {
    pub frames: Vec<DecodedFrame>,
    /// How many times it plays; 0 is forever.
    pub loops: u16,
    pub format: &'static str,
    pub color: ColorManagement,
}

impl Animation {
    pub fn duration(&self) -> Rational {
        self.frames.iter().fold(Rational::ZERO, |sum, f| sum + f.delay)
    }
}

/// The plays a GIF asks for, from its NETSCAPE2.0 block: 1 without one, 0 for forever.
fn gif_loops(bytes: &[u8]) -> u16 {
    // Extension introducer, application label, block size 11, then the NETSCAPE2.0 loop block.
    const TAG: &[u8] = b"\x21\xff\x0bNETSCAPE2.0\x03\x01";
    bytes
        .windows(TAG.len() + 2)
        .find(|w| w.starts_with(TAG))
        .map_or(1, |w| match u16::from_le_bytes([w[TAG.len()], w[TAG.len() + 1]]) {
            0 => 0,
            n => n.saturating_add(1),
        })
}

fn loops_of(count: LoopCount) -> u16 {
    match count {
        LoopCount::Infinite => 0,
        LoopCount::Finite(n) => u16::try_from(n.get()).unwrap_or(u16::MAX),
    }
}

/// Whether `bytes` are an animated GIF, APNG or WebP, with more than one frame. Reads no more of
/// the file than it must: the headers of PNG and WebP, the first two frames of a GIF.
pub fn is_animated(bytes: &[u8]) -> bool {
    let Ok(reader) = ImageReader::new(Cursor::new(bytes)).with_guessed_format() else {
        return false;
    };
    match reader.format() {
        Some(ImageFormat::Gif) => GifDecoder::new(Cursor::new(bytes))
            .is_ok_and(|decoder| decoder.into_frames().take(2).filter(Result::is_ok).count() == 2),
        Some(ImageFormat::Png) => PngDecoder::with_limits(Cursor::new(bytes), limits())
            .is_ok_and(|decoder| decoder.is_apng().unwrap_or(false)),
        Some(ImageFormat::WebP) => WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|decoder| decoder.has_animation()),
        _ => false,
    }
}

/// Decodes every frame of an animated GIF, APNG or WebP; any other image gives one frame.
/// Frames share one layout: alpha is kept on all of them when any is translucent.
pub fn decode_frames(bytes: &[u8], options: &DecodeOptions) -> Result<Animation, Error> {
    let format = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?
        .format();
    let (frames, loops, icc, name): (image::Frames<'_>, u16, Option<Vec<u8>>, &'static str) = match format {
        Some(ImageFormat::Gif) => {
            let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
            decoder.set_limits(limits())?;
            (decoder.into_frames(), gif_loops(bytes), None, "gif")
        }
        Some(ImageFormat::Png) => {
            let mut decoder = PngDecoder::with_limits(Cursor::new(bytes), limits())?;
            if !decoder.is_apng()? {
                return single(bytes, options);
            }
            let icc = decoder.icc_profile()?;
            let apng = decoder.apng()?;
            let loops = loops_of(apng.loop_count());
            (apng.into_frames(), loops, icc, "png")
        }
        Some(ImageFormat::WebP) => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
            if !decoder.has_animation() {
                return single(bytes, options);
            }
            // WebP's decoder takes no limits; the canvas is checked before frames are allocated.
            let (w, h) = decoder.dimensions();
            check_size(w.into(), h.into(), 4)?;
            let icc = decoder.icc_profile()?;
            let loops = loops_of(decoder.loop_count());
            (decoder.into_frames(), loops, icc, "webp")
        }
        _ => return single(bytes, options),
    };
    let plan: ColorPlan = color_for(icc.as_deref(), 3, options);
    let mut out = Vec::new();
    let mut memory = 0u64;
    for frame in frames {
        let frame = frame?;
        if out.len() == MAX_FRAMES {
            return Err(Error::Limit(format!("more than {MAX_FRAMES} frames")));
        }
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = Rational::new(i64::from(num), i64::from(den.max(1)) * 1000).unwrap_or(Rational::ZERO);
        let buffer = frame.into_buffer();
        memory += u64::from(buffer.width()) * u64::from(buffer.height()) * 16;
        if memory > MAX_ALLOC {
            return Err(Error::Limit(format!(
                "{} frames need more than {MAX_ALLOC} bytes",
                out.len() + 1
            )));
        }
        let image = to_linear(DynamicImage::ImageRgba8(buffer), Layout::Rgba, 8, &plan)?;
        out.push(DecodedFrame { image, delay });
    }
    if out.is_empty() {
        return Err(Error::Invalid("an animation without frames".into()));
    }
    if out.iter().any(|f| f.image.layout().has_alpha()) {
        out = out.into_iter().map(with_alpha).collect::<Result<_, _>>()?;
    }
    Ok(Animation {
        frames: out,
        loops,
        format: name,
        color: plan.management,
    })
}

/// The frame with an opaque alpha plane if it has none.
fn with_alpha(frame: DecodedFrame) -> Result<DecodedFrame, Error> {
    let layout = match frame.image.layout() {
        Layout::Gray => Layout::GrayAlpha,
        Layout::Rgb => Layout::Rgba,
        _ => return Ok(frame),
    };
    let (w, h, transfer) = (frame.image.width(), frame.image.height(), frame.image.transfer());
    let mut planes = frame.image.into_planes();
    planes.push(Plane::new(w, h, 1.0));
    Ok(DecodedFrame {
        image: Image::new(layout, transfer, planes)?,
        delay: frame.delay,
    })
}

fn single(bytes: &[u8], options: &DecodeOptions) -> Result<Animation, Error> {
    let decoded = crate::decode_with(bytes, options)?;
    Ok(Animation {
        frames: vec![DecodedFrame {
            image: decoded.image,
            delay: Rational::ZERO,
        }],
        loops: 1,
        format: decoded.format,
        color: decoded.color,
    })
}
