//! Palette generation (median cut, Wu, octree, k-means++ in OKLab, NeuQuant), palette operations,
//! and the color limits of retro hardware (design §9.2).
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32. Methods
//! that choose at random take a seed and draw from [`dither_base::hash`], so the same inputs give
//! the same palette everywhere.

mod create;
mod generate;
pub mod hardware;
mod ops;
mod pixels;

use dither_base::Cancelled;
use dither_color::PaletteError;

pub use create::{Harmony, grays, harmony, oklch_in_gamut, ramp, ramp_through, uniform};
pub use generate::{Method, Settings, generate};
pub use ops::{SortKey, cycle, cycle_smooth, dedupe, interpolate, lock, merge, sort, sort_order};
pub use pixels::{Histogram, pixels};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the image has no opaque pixels to take colors from")]
    NoPixels,
    #[error("{locked} locked colors do not fit in a palette of {count}")]
    TooManyLocked { locked: usize, count: usize },
    #[error("{0} colors; a palette has 1 to 256")]
    Count(usize),
    #[error(transparent)]
    Palette(#[from] PaletteError),
    #[error("cancelled")]
    Cancelled(#[from] Cancelled),
}
