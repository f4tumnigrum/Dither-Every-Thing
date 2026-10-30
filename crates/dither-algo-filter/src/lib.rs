//! L1: filters, edges and structure, geometry and resampling of `f32` planes.
//!
//! Everything here is a pure function from planes and settings to planes. Work splits over bands of
//! rows with fixed boundaries (`dither_base::par`), so results do not depend on the thread count.
//! Reads past an edge repeat the border samples unless a function says otherwise. Filters that can
//! run long take a `CancelToken`. Filters that compare whole pixels (bilateral, Kuwahara, non-local
//! means, the pixel-art upscalers) take the channels of an image together, up to four.

mod blur;
mod edge;
mod geom;
mod morph;
mod resample;
mod resize;
mod sharpen;
mod util;

pub use blur::{
    Anisotropic, Denoise, MEDIAN_MAX_RADIUS, anisotropic_kuwahara, bilateral, box_blur, denoise, guided, kuwahara,
    median,
};
pub use edge::{Etf, Operator, Xdog, canny, dog, dog_lines, etf, gradient, magnitude, structure_tensor, tangent, xdog};
pub use geom::{Edge, Homography, Interp, crop, flip, offset, perspective, rotate, rotated_size, sample, tile, warp};
pub use morph::{Morph, Shape, dilate, erode, morphology};
pub use resample::{Filter, resample, scale2x, scale3x};
pub use resize::{resize, resize_image};
pub use sharpen::{blur, unsharp};
