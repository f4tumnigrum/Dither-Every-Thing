//! QOI, TGA, ICO, JPEG thumbnails, and shrinking pictures for thumbnails.

use dither_base::{Image, Layout, Plane, Transfer};
use dither_color::transfer::{decode_u8, encode_u8};
use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::qoi::QoiEncoder;
use image::codecs::tga::TgaEncoder;
use image::{ExtendedColorType, ImageEncoder};

use crate::encode::EncodeOptions;
use crate::raster::{Picture, Raster};
use crate::{Encoded, Error, Warning};

/// Gray, gray with alpha, RGB or RGBA 8-bit samples, the fewest channels that hold the raster.
fn compact(raster: &Raster, allow_gray: bool) -> (Vec<u8>, ExtendedColorType, bool) {
    let gray = allow_gray
        && match raster {
            Raster::Paletted(p) => p.palette.iter().all(|c| c.is_gray()),
            Raster::Samples(s) => s.is_gray(),
        };
    let alpha = match raster {
        Raster::Paletted(p) => p.transparent.is_some(),
        Raster::Samples(s) => !s.is_opaque(),
    };
    let (channels, color) = match (gray, alpha) {
        (true, false) => (1, ExtendedColorType::L8),
        (true, true) => (2, ExtendedColorType::La8),
        (false, false) => (3, ExtendedColorType::Rgb8),
        (false, true) => (4, ExtendedColorType::Rgba8),
    };
    let samples = raster.samples(channels);
    let reduced = samples.sixteen();
    (samples.to_u8(), color, reduced)
}

/// Encodes a QOI image (RGB or RGBA).
pub fn encode_qoi(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let (data, color, reduced) = compact(&raster, false);
    let mut out = Vec::new();
    QoiEncoder::new(&mut out).write_image(&data, raster.width(), raster.height(), color)?;
    Ok(Encoded::new(out).warn(Warning::Reduced16To8, reduced))
}

/// Encodes a run-length compressed TGA (gray, RGB or RGBA).
pub fn encode_tga(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let (data, color, reduced) = compact(&raster, true);
    let mut out = Vec::new();
    TgaEncoder::new(&mut out).write_image(&data, raster.width(), raster.height(), color)?;
    Ok(Encoded::new(out).warn(Warning::Reduced16To8, reduced))
}

/// Encodes an ICO holding one 32-bit PNG image (what Windows Vista and later read), at most 256
/// pixels on a side.
pub fn encode_ico(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let (w, h) = (raster.width(), raster.height());
    if w > 256 || h > 256 {
        return Err(Error::Unsupported(format!("icons are at most 256×256, not {w}×{h}")));
    }
    let samples = raster.samples(4);
    let mut png = Vec::new();
    let mut encoder = ::png::Encoder::new(&mut png, w, h);
    encoder.set_color(::png::ColorType::Rgba);
    encoder.set_depth(::png::BitDepth::Eight);
    encoder.set_source_srgb(::png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&samples.to_u8())?;
    writer.finish()?;
    let frame = IcoFrame::with_encoded(png, w, h, ExtendedColorType::Rgba8)?;
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&[frame])?;
    Ok(Encoded::new(out).warn(Warning::Reduced16To8, samples.sixteen()))
}

/// Encodes a JPEG no larger than `max_side` on a side, for previews and thumbnails only: JPEG blurs
/// and rings the fine, high-contrast patterns dithering makes, so the result always carries
/// [`Warning::LossyJpeg`]. Transparency is composited over white.
pub fn encode_jpeg_thumbnail(picture: Picture<'_>, max_side: u32, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let full = thumbnail_raster(&raster, max_side)?;
    let alpha = full.layout().has_alpha();
    let gray = full.layout().color_channels() == 1;
    let (w, h) = (full.width(), full.height());
    let n = (w * h) as usize;
    let a = |i: usize| full.alpha().map_or(1.0, |p| p.as_slice()[i]);
    let channel = |c: usize, i: usize| {
        let v = full.planes()[c].as_slice()[i];
        encode_u8(v * a(i) + (1.0 - a(i)))
    };
    let (data, color): (Vec<u8>, ExtendedColorType) = if gray {
        ((0..n).map(|i| channel(0, i)).collect(), ExtendedColorType::L8)
    } else {
        (
            (0..n)
                .flat_map(|i| [channel(0, i), channel(1, i), channel(2, i)])
                .collect(),
            ExtendedColorType::Rgb8,
        )
    };
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, options.quality.clamp(1, 100)).write_image(&data, w, h, color)?;
    Ok(Encoded::new(out)
        .warn(Warning::LossyJpeg, true)
        .warn(Warning::AlphaDropped, alpha))
}

/// The picture shrunk to fit `max_side` (never enlarged), averaging in linear light so dithered
/// patterns turn into the tones they stand for. For project thumbnails and previews.
pub fn thumbnail(picture: Picture<'_>, max_side: u32) -> Result<Image, Error> {
    thumbnail_raster(&picture.raster(1, false)?, max_side)
}

fn thumbnail_raster(raster: &Raster, max_side: u32) -> Result<Image, Error> {
    let (w, h) = (raster.width(), raster.height());
    let max_side = max_side.max(1);
    let (ow, oh) = if w.max(h) <= max_side {
        (w, h)
    } else if w >= h {
        (
            max_side,
            ((u64::from(h) * u64::from(max_side) + u64::from(w) / 2) / u64::from(w)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(w) * u64::from(max_side) + u64::from(h) / 2) / u64::from(h)).max(1) as u32,
            max_side,
        )
    };
    let rgba = raster.rgba8();
    let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let gray = rgba.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2]);
    let span = |o: u32, out: u32, len: u32| {
        let start = (u64::from(o) * u64::from(len) / u64::from(out)) as u32;
        let end = ((u64::from(o + 1) * u64::from(len)).div_ceil(u64::from(out)) as u32).max(start + 1);
        start..end.min(len)
    };
    let mut planes: Vec<Vec<f32>> = (0..4).map(|_| Vec::with_capacity((ow * oh) as usize)).collect();
    for oy in 0..oh {
        let ys = span(oy, oh, h);
        for ox in 0..ow {
            let xs = span(ox, ow, w);
            let (mut sum, mut weight, mut count) = ([0.0f32; 3], 0.0f32, 0.0f32);
            for y in ys.clone() {
                for x in xs.clone() {
                    let p = &rgba[((y * w + x) * 4) as usize..][..4];
                    let a = f32::from(p[3]) / 255.0;
                    for c in 0..3 {
                        sum[c] += decode_u8(p[c]) * a;
                    }
                    weight += a;
                    count += 1.0;
                }
            }
            for c in 0..3 {
                planes[c].push(if weight > 0.0 { sum[c] / weight } else { 0.0 });
            }
            planes[3].push(weight / count);
        }
    }
    let mut planes: Vec<Plane<f32>> = planes
        .into_iter()
        .map(|data| Plane::from_vec(ow, oh, data))
        .collect::<Result<_, _>>()?;
    let alpha = planes.pop().expect("four planes");
    let mut kept = if gray { vec![planes.swap_remove(0)] } else { planes };
    let layout = match (gray, opaque) {
        (true, true) => Layout::Gray,
        (true, false) => Layout::GrayAlpha,
        (false, true) => Layout::Rgb,
        (false, false) => Layout::Rgba,
    };
    if !opaque {
        kept.push(alpha);
    }
    Ok(Image::new(layout, Transfer::Linear, kept)?)
}
