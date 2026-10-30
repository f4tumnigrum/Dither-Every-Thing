//! Analysis: histograms, waveform and vectorscope, palette and character usage, perceptual error
//! (contrast-sensitivity filtered) and flicker measures.
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32.
//!
//! These are the quality measures of design §15.2, used both by tests and by the analysis tools in
//! the UI. Sums run in a fixed order (row by row, then band by band), so results do not depend on
//! the number of threads.

mod error;
mod fft;
mod flicker;
mod heat;
mod histogram;
mod perceptual;
mod scope;
mod usage;

pub use error::Error;
pub use flicker::{Flicker, accumulate, flicker, still_regions};
pub use heat::{heatmap, ramp};
pub use histogram::{Channel, Histogram, histogram, histogram_image};
pub use perceptual::{Csf, CsfModel, PerceptualError, csf_filter, mean_tone, perceptual_error};
pub use scope::{chroma, vectorscope, waveform};
pub use usage::{CharUsage, char_usage, palette_usage};

/// Rows per band, for cancellation checks and parallel loops.
const BAND: usize = dither_base::par::BAND_ROWS;

/// Checks that `actual` has the size `expected`.
pub(crate) fn same_size(expected: (u32, u32), actual: (u32, u32)) -> Result<(), Error> {
    if expected == actual {
        Ok(())
    } else {
        Err(Error::Size { expected, actual })
    }
}

/// The color channels of row `y` of `image`, gray repeated.
pub(crate) fn rgb_row(image: &dither_base::Image, y: u32) -> [&[f32]; 3] {
    match image.color_planes() {
        [gray] => [gray.row(y); 3],
        planes => [planes[0].row(y), planes[1].row(y), planes[2].row(y)],
    }
}
