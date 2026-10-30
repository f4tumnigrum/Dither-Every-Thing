//! L0 of the engine: buffers, geometry, deterministic noise, cancellation and the parallel loop.
//!
//! Nothing here touches files, threads, clocks or platform APIs, so it builds for `wasm32-unknown-unknown`.

mod cancel;
pub mod clock;
mod error;
pub mod hash;
mod image;
pub mod par;
mod plane;
mod rect;
mod semantic;

pub use cancel::{CancelToken, Cancelled};
pub use error::Error;
pub use image::{Image, Layout, Transfer};
pub use plane::Plane;
pub use rect::Rect;
pub use semantic::{
    Bitmap1, Cell, CharGrid, GlyphAtlas, Path, PathSet, PenLayer, Point, PointSet, ThresholdMap, cell_flags,
};
