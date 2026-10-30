//! L0 of the engine: color math and palettes.
//!
//! Transcendental functions come from `libm`, so conversions give the same bits on every platform.

mod builtin;
mod formats;
mod indexed;
mod lab;
mod matcher;
mod metric;
mod nearest;
mod oklab;
mod palette;
mod rgb;
mod space;
pub mod transfer;

pub use builtin::{BUILTINS, Builtin, builtin};
pub use indexed::Indexed;
pub use lab::{ciede2000, lab_d50_to_linear, lab_to_linear, linear_to_lab};
pub use matcher::{GRID_FROM, Matcher};
pub use metric::{LIGHTNESS_WEIGHT, Metric};
pub use nearest::Nearest;
pub use oklab::{linear_to_oklab, linear_to_oklch, oklab_to_linear, oklab_to_oklch, oklch_to_linear, oklch_to_oklab};
pub use palette::{MAX_COLORS, Palette, PaletteError};
pub use rgb::Rgb8;
pub use space::{Space, luminance};
