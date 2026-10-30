//! Print: angled AM and FM screens, CMYK and spot/Riso separation, overprint simulation, dot range
//! limits, dot gain compensation, registration marks and physical-mosaic charts.
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32.
//!
//! Coverage is ink: a plane of `0..=1` where 1 is solid ink. Screens follow the threshold convention
//! of [`dither_algo_halftone`] (low thresholds light up first), so a [`Screen`]'s matrix works as an
//! ordered-dithering map, and screening a coverage `c` is ordered dithering of the tone `1 − c`.
//!
//! Not here: ICC-based separation. It needs a colour management engine such as Little CMS (C, via
//! the `lcms2` crate), which does not belong in a pure, wasm32-clean L1 crate; [`Separation`] is
//! the profile-free GCR/UCR model instead, and ICC separation belongs in L3.

mod cmyk;
mod curve;
mod font;
mod mosaic;
mod oklab;
mod overprint;
mod plate;
mod screen;
mod spot;

pub use cmyk::{BlackGeneration, PROCESS_ANGLES, PROCESS_INKS, Separation};
pub use curve::Curve;
pub use font::{draw_text, text_width};
pub use mosaic::{
    BUILTIN_MOSAICS, Bom, BomEntry, BuiltinMosaic, ChartOptions, MosaicColor, MosaicOptions, MosaicPalette,
    area_average, chart, grid_size, quantize,
};
pub use overprint::{Grain, Layer, overprint};
pub use plate::{DotGain, DotRange, Marks, RangeMode, film, with_marks};
pub use screen::{DotShape, Screen, ScreenKind, ScreenSpec, inked};
pub use spot::{InkSet, MAX_INKS, SpotLut};

use dither_base::Cancelled;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("line {line}: {problem}")]
    Line { line: usize, problem: String },
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
}

impl Error {
    pub(crate) fn invalid(message: impl std::fmt::Display) -> Self {
        Self::Invalid(message.to_string())
    }
}
