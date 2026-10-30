//! Lossless WebP: stills through `image-webp`'s VP8L encoder, and animations by muxing its frames
//! into RIFF `ANIM`/`ANMF` chunks (the WebP container specification, Google 2010–2023).

use image_webp::{ColorType, WebPEncoder};

use crate::encode::{AnimOptions, EncodeOptions};
use crate::png::crop;
use crate::raster::{Frame, Picture, Planned, Raster, Samples, delay_in, frame_rasters, plan_frames};
use crate::{Encoded, Error, Warning};

/// The largest canvas side WebP stores (24-bit sizes, but VP8L frames hold 14 bits).
const MAX_WEBP_SIDE: u32 = 16_384;

/// The samples WebP takes for a raster: gray, gray with alpha, RGB or RGBA at 8 bits.
fn webp_samples(raster: &Raster) -> (Samples, ColorType) {
    let gray = match raster {
        Raster::Paletted(p) => p.palette.iter().all(|c| c.is_gray()),
        Raster::Samples(s) => s.is_gray(),
    };
    let alpha = raster.has_alpha()
        && match raster {
            Raster::Samples(s) => !s.is_opaque(),
            Raster::Paletted(p) => p.transparent.is_some(),
        };
    let (channels, color) = match (gray, alpha) {
        (true, false) => (1, ColorType::L8),
        (true, true) => (2, ColorType::La8),
        (false, false) => (3, ColorType::Rgb8),
        (false, true) => (4, ColorType::Rgba8),
    };
    (raster.samples(channels), color)
}

fn check_side(width: u32, height: u32) -> Result<(), Error> {
    if width > MAX_WEBP_SIDE || height > MAX_WEBP_SIDE {
        return Err(Error::Unsupported(format!(
            "WebP holds at most {MAX_WEBP_SIDE}×{MAX_WEBP_SIDE} pixels, not {width}×{height}"
        )));
    }
    Ok(())
}

/// A VP8L bitstream for `data`, taken out of the simple container the encoder writes.
fn vp8l(data: &[u8], width: u32, height: u32, color: ColorType) -> Result<Vec<u8>, Error> {
    let mut file = Vec::new();
    WebPEncoder::new(&mut file).encode(data, width, height, color)?;
    // RIFF <size> WEBP VP8L <size> <data>
    let size = u32::from_le_bytes([file[16], file[17], file[18], file[19]]) as usize;
    if &file[12..16] != b"VP8L" || file.len() < 20 + size {
        return Err(Error::Invalid("unexpected output from the WebP encoder".into()));
    }
    Ok(file[20..20 + size].to_vec())
}

/// Encodes a lossless WebP still.
pub fn encode_webp(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    check_side(raster.width(), raster.height())?;
    let (samples, color) = webp_samples(&raster);
    let reduced = samples.sixteen();
    let mut out = Vec::new();
    WebPEncoder::new(&mut out).encode(&samples.to_u8(), samples.width, samples.height, color)?;
    Ok(Encoded::new(out).warn(Warning::Reduced16To8, reduced))
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

fn u24(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes()[..3]);
}

/// Encodes a lossless animated WebP. Each frame replaces its rectangle without blending, so
/// transparent pixels stay transparent; with `optimize`, frames hold only what changed (from an
/// even offset, as WebP requires) and repeats are merged.
pub fn encode_webp_animation(frames: &[Frame<'_>], options: &AnimOptions) -> Result<Encoded, Error> {
    let rasters = frame_rasters(frames, options.scale, false, options.transparent)?;
    let (width, height) = (rasters[0].0.width(), rasters[0].0.height());
    check_side(width, height)?;
    let alpha = rasters.iter().any(|(r, _)| match r {
        Raster::Samples(s) => !s.is_opaque(),
        Raster::Paletted(p) => p.transparent.is_some(),
    });
    let mut body = Vec::new();
    let mut flags = 1 << 1; // animation
    if alpha {
        flags |= 1 << 4;
    }
    let mut vp8x = vec![flags, 0, 0, 0];
    u24(&mut vp8x, width - 1);
    u24(&mut vp8x, height - 1);
    chunk(&mut body, b"VP8X", &vp8x);
    let mut anim = vec![0, 0, 0, 0];
    anim.extend_from_slice(&options.loops.to_le_bytes());
    chunk(&mut body, b"ANIM", &anim);

    // Frame offsets are stored halved, so rectangles start on even coordinates.
    let kept = plan_frames(&rasters, options.optimize, |(x, y, w, h)| {
        (x & !1, y & !1, w + (x & 1), h + (y & 1))
    });
    let mut rounded = false;
    let mut reduced = false;
    for Planned { index, delay, rect } in kept {
        let (samples, color) = webp_samples(&rasters[index].0);
        reduced |= samples.sixteen();
        let full = samples.to_u8();
        let sub = crop(&full, width, usize::from(samples.channels), rect);
        let bitstream = vp8l(&sub, rect.2, rect.3, color)?;
        let (ms, changed) = delay_in(delay, 1000, 0xff_ffff);
        rounded |= changed;
        let mut anmf = Vec::with_capacity(16 + 8 + bitstream.len());
        u24(&mut anmf, rect.0 / 2);
        u24(&mut anmf, rect.1 / 2);
        u24(&mut anmf, rect.2 - 1);
        u24(&mut anmf, rect.3 - 1);
        u24(&mut anmf, ms as u32);
        anmf.push(1 << 1); // do not blend, do not dispose
        chunk(&mut anmf, b"VP8L", &bitstream);
        chunk(&mut body, b"ANMF", &anmf);
    }
    let mut out = Vec::with_capacity(12 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    Ok(Encoded::new(out)
        .warn(Warning::Reduced16To8, reduced)
        .warn(Warning::DelayRounded, rounded))
}
