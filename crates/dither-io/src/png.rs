use std::io::Write;

use dither_color::{Indexed, Rgb8};
use png::{BitDepth, BlendOp, ColorType, Compression, DisposeOp, Encoder, SrgbRenderingIntent};

use crate::decode::MAX_SIDE;
use crate::encode::{AnimOptions, EncodeOptions};
use crate::raster::{
    Frame, Paletted, Picture, Planned, Raster, Rect, SampleData, Samples, frame_rasters, merge_palettes, plan_frames,
};
use crate::{Encoded, Error, Warning};

/// The fewest bits per pixel that hold every index of a palette of `len` colors.
fn depth(len: usize) -> (BitDepth, usize) {
    match len {
        0..=2 => (BitDepth::One, 1),
        3..=4 => (BitDepth::Two, 2),
        5..=16 => (BitDepth::Four, 4),
        _ => (BitDepth::Eight, 8),
    }
}

/// Encodes an indexed PNG with the palette and an sRGB chunk, each pixel blown up to a
/// `scale`×`scale` block. Rows stream out one at a time, so the enlarged image is never in memory.
pub fn encode_png(indexed: &Indexed, scale: u32) -> Result<Vec<u8>, Error> {
    let scale = scale.max(1);
    let (width, height) = (
        u64::from(indexed.width()) * u64::from(scale),
        u64::from(indexed.height()) * u64::from(scale),
    );
    if width > u64::from(MAX_SIDE) || height > u64::from(MAX_SIDE) {
        return Err(Error::TooLarge {
            width,
            height,
            limit: MAX_SIDE,
        });
    }
    let (bit_depth, bits) = depth(indexed.palette().len());
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(ColorType::Indexed);
    encoder.set_depth(bit_depth);
    encoder.set_palette(indexed.palette().to_rgb_bytes());
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_compression(Compression::Balanced);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    let mut row = vec![0u8; (width as usize * bits).div_ceil(8)];
    let per_byte = 8 / bits;
    for source in indexed.indices().rows() {
        row.fill(0);
        for (x, &index) in source.iter().enumerate() {
            for i in x * scale as usize..(x + 1) * scale as usize {
                let shift = 8 - bits * (i % per_byte + 1);
                row[i / per_byte] |= index << shift;
            }
        }
        for _ in 0..scale {
            stream.write_all(&row).map_err(png::EncodingError::from)?;
        }
    }
    stream.finish()?;
    writer.finish()?;
    Ok(out)
}

/// Encodes a PNG: indexed at 1, 2, 4 or 8 bits for indexed pictures and bitmaps, gray, gray with
/// alpha, RGB or RGBA at 8 or 16 bits for images. Tagged sRGB.
pub fn encode_png_with(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let mut raster = picture.raster(options.scale, options.sixteen)?;
    if let (Raster::Paletted(p), Some(t)) = (&mut raster, options.transparent)
        && usize::from(t) < p.palette.len()
    {
        p.transparent = Some(t);
    }
    let (width, height) = (raster.width(), raster.height());
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, width, height);
    let data = match &raster {
        Raster::Paletted(p) => {
            configure_paletted(&mut encoder, &p.palette, p.transparent);
            pack(&p.indices, width, height, depth(p.palette.len()).1)
        }
        Raster::Samples(s) => configure_samples(&mut encoder, s),
    };
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_compression(Compression::Balanced);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&data)?;
    writer.finish()?;
    optimize(out, options.optimize)
}

#[cfg(feature = "oxipng")]
fn optimize(bytes: Vec<u8>, on: bool) -> Result<Encoded, Error> {
    if !on {
        return Ok(Encoded::new(bytes));
    }
    let options = oxipng::Options::from_preset(2);
    let smaller = oxipng::optimize_from_memory(&bytes, &options).map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(Encoded::new(if smaller.len() < bytes.len() { smaller } else { bytes }))
}

#[cfg(not(feature = "oxipng"))]
fn optimize(bytes: Vec<u8>, on: bool) -> Result<Encoded, Error> {
    Ok(Encoded::new(bytes).warn(Warning::NotOptimized, on))
}

fn configure_paletted<W: Write>(encoder: &mut Encoder<'_, W>, palette: &[Rgb8], transparent: Option<u8>) {
    encoder.set_color(ColorType::Indexed);
    encoder.set_depth(depth(palette.len()).0);
    encoder.set_palette(palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect::<Vec<u8>>());
    if let Some(t) = transparent {
        let mut trns = vec![255u8; usize::from(t) + 1];
        trns[usize::from(t)] = 0;
        encoder.set_trns(trns);
    }
}

/// Sets the color type and depth for `samples` and returns their bytes, big-endian at 16 bits.
fn configure_samples<W: Write>(encoder: &mut Encoder<'_, W>, samples: &Samples) -> Vec<u8> {
    encoder.set_color(match samples.channels {
        1 => ColorType::Grayscale,
        2 => ColorType::GrayscaleAlpha,
        3 => ColorType::Rgb,
        _ => ColorType::Rgba,
    });
    match &samples.data {
        SampleData::U8(d) => {
            encoder.set_depth(BitDepth::Eight);
            d.clone()
        }
        SampleData::U16(d) => {
            encoder.set_depth(BitDepth::Sixteen);
            d.iter().flat_map(|v| v.to_be_bytes()).collect()
        }
    }
}

/// Packs one index per byte into rows of `bits`-bit indices, each row starting on a byte.
pub(crate) fn pack(indices: &[u8], width: u32, height: u32, bits: usize) -> Vec<u8> {
    if bits == 8 {
        return indices.to_vec();
    }
    let stride = (width as usize * bits).div_ceil(8);
    let per_byte = 8 / bits;
    let mut out = vec![0u8; stride * height as usize];
    for (y, row) in indices.chunks_exact(width as usize).enumerate() {
        for (x, &index) in row.iter().enumerate() {
            let shift = 8 - bits * (x % per_byte + 1);
            out[y * stride + x / per_byte] |= index << shift;
        }
    }
    out
}

/// The part of a row-major buffer of `per`-element pixels inside a rectangle.
pub(crate) fn crop<T: Copy>(data: &[T], width: u32, per: usize, (x, y, w, h): Rect) -> Vec<T> {
    let mut out = Vec::with_capacity((w * h) as usize * per);
    for row in y..y + h {
        let start = (row * width + x) as usize * per;
        out.extend_from_slice(&data[start..start + w as usize * per]);
    }
    out
}

/// Encodes an animated PNG. Frames with one palette, or palettes that fit one shared palette, are
/// stored indexed; otherwise frames are stored in true color (APNG has a single palette).
/// With `optimize`, frames store only the rectangle that changed and repeated frames are merged.
pub fn encode_apng(frames: &[Frame<'_>], options: &AnimOptions) -> Result<Encoded, Error> {
    let rasters = frame_rasters(frames, options.scale, false, options.transparent)?;
    let (width, height) = (rasters[0].0.width(), rasters[0].0.height());
    let shared = shared_palette(&rasters);
    let truecolor = shared.is_none();
    let alpha = rasters.iter().any(|(r, _)| r.has_alpha());
    // Each frame as full-canvas data in the stored form: indices or 8-bit samples.
    let mut stored: Vec<Vec<u8>> = Vec::with_capacity(rasters.len());
    let per = match &shared {
        Some(_) => 1,
        None if alpha => 4,
        None => 3,
    };
    let mut reduced = false;
    for (i, (raster, _)) in rasters.iter().enumerate() {
        let data = match (&shared, raster) {
            (Some((_, _, maps)), Raster::Paletted(p)) => p.indices.iter().map(|&j| maps[i][usize::from(j)]).collect(),
            (_, r) => {
                let s = r.samples(per as u8);
                reduced |= s.sixteen();
                s.to_u8()
            }
        };
        stored.push(data);
    }
    let kept = plan_frames(&rasters, options.optimize, |rect| rect);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, width, height);
    match &shared {
        Some((palette, transparent, _)) => configure_paletted(&mut encoder, palette, *transparent),
        None => encoder.set_color(if alpha { ColorType::Rgba } else { ColorType::Rgb }),
    }
    let (bit_depth, bits) = shared.as_ref().map_or((BitDepth::Eight, 8), |(p, _, _)| depth(p.len()));
    encoder.set_depth(bit_depth);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_compression(Compression::Balanced);
    encoder.set_animated(kept.len() as u32, u32::from(options.loops))?;
    let mut writer = encoder.write_header()?;
    let mut rounded = false;
    for Planned { index, delay, rect } in kept {
        let (num, den, changed) = apng_delay(delay);
        rounded |= changed;
        writer.reset_frame_position()?;
        writer.set_frame_dimension(rect.2, rect.3)?;
        writer.set_frame_position(rect.0, rect.1)?;
        writer.set_frame_delay(num, den)?;
        writer.set_blend_op(BlendOp::Source)?;
        writer.set_dispose_op(DisposeOp::None)?;
        let sub = crop(&stored[index], width, per, rect);
        let packed = if shared.is_some() {
            pack(&sub, rect.2, rect.3, bits)
        } else {
            sub
        };
        writer.write_image_data(&packed)?;
    }
    writer.finish()?;
    Ok(Encoded::new(out)
        .warn(
            Warning::Truecolor,
            truecolor && rasters.iter().all(|(r, _)| matches!(r, Raster::Paletted(_))),
        )
        .warn(Warning::Reduced16To8, reduced)
        .warn(Warning::DelayRounded, rounded))
}

/// A palette every frame fits: its colors, the transparent index, and per-frame index maps.
pub(crate) type Shared = (Vec<Rgb8>, Option<u8>, Vec<Vec<u8>>);

/// The palette all frames can share, if every frame is paletted and their colors fit 256.
pub(crate) fn shared_palette(rasters: &[(Raster, dither_graph::Rational)]) -> Option<Shared> {
    let paletted: Vec<&Paletted> = rasters
        .iter()
        .map(|(r, _)| match r {
            Raster::Paletted(p) => Some(p),
            Raster::Samples(_) => None,
        })
        .collect::<Option<_>>()?;
    let first = paletted[0];
    if paletted
        .iter()
        .all(|p| p.palette == first.palette && p.transparent == first.transparent)
    {
        let identity: Vec<u8> = (0..first.palette.len()).map(|i| i as u8).collect();
        return Some((first.palette.clone(), first.transparent, vec![identity; paletted.len()]));
    }
    // Transparent entries all become one entry, after the colors.
    let any_transparent = paletted.iter().any(|p| p.transparent.is_some());
    let limit = if any_transparent { 255 } else { 256 };
    let (mut palette, mut maps) = merge_palettes(&paletted, limit)?;
    let transparent = any_transparent.then(|| {
        palette.push(Rgb8::BLACK);
        (palette.len() - 1) as u8
    });
    for (map, p) in maps.iter_mut().zip(&paletted) {
        if let (Some(t), Some(shared_t)) = (p.transparent, transparent) {
            map[usize::from(t)] = shared_t;
        }
    }
    Some((palette, transparent, maps))
}

/// An APNG delay as a fraction of 16-bit numbers, and whether it had to be approximated.
fn apng_delay(delay: dither_graph::Rational) -> (u16, u16, bool) {
    let (n, d) = (delay.num(), delay.den());
    if let (Ok(n), Ok(d)) = (u16::try_from(n), u16::try_from(d)) {
        return (n, d, false);
    }
    let (ms, _) = crate::raster::delay_in(delay, 1000, 65535);
    (ms as u16, 1000, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;
    use dither_base::Plane;
    use dither_color::{Palette, Rgb8};

    fn round_trip(palette: Palette, scale: u32) {
        let len = palette.len() as u32;
        let indices = Plane::from_fn(5, 3, |x, y| ((x + y * 5) % len) as u8);
        let colors = palette.colors().to_vec();
        let png = encode_png(&Indexed::new(indices.clone(), palette), scale).unwrap();
        let decoded = decode(&png).unwrap().image;
        assert_eq!((decoded.width(), decoded.height()), (5 * scale, 3 * scale));
        for y in 0..decoded.height() {
            for x in 0..decoded.width() {
                let expected = colors[indices.get(x / scale, y / scale) as usize];
                let planes = decoded.color_planes();
                let got = if planes.len() == 1 {
                    let v = planes[0].get(x, y);
                    [v, v, v]
                } else {
                    [planes[0].get(x, y), planes[1].get(x, y), planes[2].get(x, y)]
                };
                assert_eq!(Rgb8::from_linear(got), expected, "({x}, {y})");
            }
        }
    }

    #[test]
    fn every_bit_depth_round_trips() {
        round_trip(Palette::named("1bit").unwrap(), 1);
        round_trip(Palette::named("gameboy").unwrap(), 3);
        round_trip(Palette::named("pico-8").unwrap(), 2);
        round_trip(Palette::named("websafe").unwrap(), 1);
    }
}
