//! Compositing: blend modes, masks (shapes, gradients, keys, brush strokes, feathering), binary-safe
//! selection between quantized results, and text layers.
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32.
//!
//! Colors are linear light with straight alpha, as everywhere in the engine. Masks are one
//! [`Plane<f32>`](dither_base::Plane) from 0 (nothing) to 1 (everything). Geometry is in output
//! pixels with pixel centres at `x + 0.5`; callers convert from composition pixels.

mod blend;
mod blur;
mod error;
mod key;
mod mask;
mod path;
mod select;
mod shape;
mod stroke;
mod text;

pub use blend::{Blend, BlendMode, blend};
pub use error::Error;
pub use key::{ChromaKey, chroma_key, luma_key};
pub use mask::{
    Combine, Extend, Gradient, MaskDither, bayer, combine, dither_mask, feather, gradient, invert, resample, threshold,
};
pub use path::{Contour, PathError, parse_path, parse_points};
pub use select::{Merged, merge_palettes, select};
pub use shape::{FillRule, Shape, TOLERANCE, shape_mask};
pub use stroke::{Stroke, stroke_mask};
pub use text::{Align, TextLayer, render_text, text_contours, text_coverage};

/// Pixel rows handled between cancellation checks and parallel bands.
const BAND: usize = dither_base::par::BAND_ROWS;

/// `0` below `edge0`, `1` above `edge1`, and the cubic Hermite step between them. When the edges
/// meet it is a plain step at `edge0`.
#[inline]
pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge0 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Checks that `actual` has the size `expected`.
pub(crate) fn same_size(expected: (u32, u32), actual: (u32, u32)) -> Result<(), Error> {
    if expected == actual {
        Ok(())
    } else {
        Err(Error::Size { expected, actual })
    }
}
