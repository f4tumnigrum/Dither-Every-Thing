//! GIF: stills and animations from indexed results, with global or per-frame palettes,
//! transparency and frame-difference rectangles. Written with the `gif` crate (MIT/Apache-2.0);
//! there is no need for a quantizing encoder, since dithered results are already indexed.

use std::borrow::Cow;

use ::gif::{DisposalMethod, Encoder, Repeat};

use crate::encode::AnimOptions;
use crate::png::{Shared, crop, shared_palette};
use crate::raster::{Frame, Paletted, Planned, Raster, delay_in, frame_rasters, plan_frames};
use crate::{Encoded, Error, Warning};

/// Where a GIF keeps its colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GifPalette {
    /// One global palette when the frames' colors fit 256, else one per frame.
    #[default]
    Auto,
    /// One global palette; an error if the frames' colors do not fit 256.
    Global,
    /// A local palette in every frame.
    PerFrame,
}

/// Options for [`encode_gif`]; the same as for other animations.
pub type GifOptions = AnimOptions;

/// Encodes frames as a GIF. Indexed pictures and bitmaps keep their palettes; images must have
/// at most 256 colors (quantize first). Frames with transparent pixels are stored whole and cleared
/// between frames, since GIF cannot replace a pixel with transparency otherwise; opaque frames
/// store only the rectangle that changed when `optimize` is on.
pub fn encode_gif(frames: &[Frame<'_>], options: &GifOptions) -> Result<Encoded, Error> {
    let rasters = frame_rasters(frames, options.scale, false, options.transparent)?;
    let (width, height) = (rasters[0].0.width(), rasters[0].0.height());
    let (Ok(w16), Ok(h16)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(Error::Unsupported(format!(
            "GIF holds at most 65535×65535 pixels, not {width}×{height}"
        )));
    };
    let mut paletted: Vec<(Paletted, dither_graph::Rational)> = Vec::with_capacity(rasters.len());
    let mut reduced = false;
    for (raster, delay) in rasters {
        let p = match raster {
            Raster::Paletted(p) => p,
            Raster::Samples(s) => {
                reduced |= s.sixteen();
                Raster::Samples(s).paletted()?
            }
        };
        paletted.push((p, delay));
    }
    let as_rasters: Vec<(Raster, dither_graph::Rational)> = paletted
        .iter()
        .map(|(p, d)| (Raster::Paletted(p.clone()), *d))
        .collect();
    let shared: Option<Shared> = match options.palette {
        GifPalette::PerFrame => None,
        GifPalette::Auto => shared_palette(&as_rasters),
        GifPalette::Global => Some(shared_palette(&as_rasters).ok_or_else(|| {
            Error::Unsupported("the frames' colors do not fit one GIF palette of 256; use per-frame palettes".into())
        })?),
    };
    let transparency = paletted
        .iter()
        .any(|(p, _)| p.transparent.is_some_and(|t| p.indices.contains(&t)));
    let global: Vec<u8> = shared
        .as_ref()
        .map(|(palette, _, _)| palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, w16, h16, &global)?;
    match options.loops {
        0 => encoder.set_repeat(Repeat::Infinite)?,
        1 => {}
        n => encoder.set_repeat(Repeat::Finite(n - 1))?,
    }
    // GIF cannot turn a pixel transparent except by clearing, so frames with transparency are
    // whole and cleared after showing.
    let whole = (0, 0, width, height);
    let kept = plan_frames(
        &as_rasters,
        options.optimize,
        |rect| if transparency { whole } else { rect },
    );
    let mut rounded = false;
    for Planned { index: i, delay, rect } in kept {
        let p = &paletted[i].0;
        let (indices, palette, transparent) = match &shared {
            Some((_, t, maps)) => (
                p.indices.iter().map(|&j| maps[i][usize::from(j)]).collect::<Vec<u8>>(),
                None,
                *t,
            ),
            None => (
                p.indices.clone(),
                Some(p.palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect::<Vec<u8>>()),
                p.transparent,
            ),
        };
        let (centis, changed) = delay_in(delay, 100, i64::from(u16::MAX));
        rounded |= changed;
        let buffer = crop(&indices, width, 1, rect);
        let frame = ::gif::Frame {
            delay: centis as u16,
            dispose: if transparency {
                DisposalMethod::Background
            } else {
                DisposalMethod::Keep
            },
            transparent,
            left: rect.0 as u16,
            top: rect.1 as u16,
            width: rect.2 as u16,
            height: rect.3 as u16,
            palette,
            buffer: Cow::Owned(buffer),
            ..::gif::Frame::default()
        };
        encoder.write_frame(&frame)?;
    }
    drop(encoder);
    Ok(Encoded::new(out)
        .warn(Warning::Reduced16To8, reduced)
        .warn(Warning::DelayRounded, rounded && frames.len() > 1))
}
