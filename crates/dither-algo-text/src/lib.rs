//! Text art: glyph atlases, character sets, matchers that pick a character and colors per cell,
//! cell-level error feedback, FIGlet and text encoders (TXT, ANSI, `.ans`, HTML, SVG).
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32.
//!
//! - [`atlas`] rasterizes a [`Charset`] from a [`Font`] (TrueType/OpenType, BDF, PSF or the
//!   built-in public-domain font8x8) and from exact procedural shapes for blocks, mosaics, shades,
//!   braille and box drawing, and analyses each glyph ([`GlyphSet`]).
//! - [`convert`] matches an image against a glyph set: by brightness, by structure (exhaustive or
//!   PCA + k-d tree), by edge direction, or by the joint glyph and colour fit of §9.4, with cell
//!   error diffusion or ordered offsets and temporal hysteresis.
//! - [`render`] draws a grid back to pixels with its atlas; [`encode`] writes and reads text formats.

pub mod atlas;
pub mod braille;
mod charset;
pub mod color;
pub mod convert;
pub mod cp437;
pub mod encode;
mod error;
pub mod feedback;
pub mod figlet;
pub mod fit;
pub mod font;
pub mod mosaic;
pub mod portrait;
pub mod procedural;
pub mod raster;
pub mod render;
pub mod sample;
pub mod search;

pub use atlas::{AtlasOptions, GlyphInfo, GlyphSet, build};
pub use charset::{CHARSETS, Charset, is_wide};
pub use color::{AnsiColors, ColorMode, Depth, Roles};
pub use convert::{Extra, FlowKind, Layout, Matcher, Options, Sampling, Search, convert, grid_size};
pub use dither_base::{Cell, CharGrid, GlyphAtlas, cell_flags};
pub use error::Error;
pub use feedback::{CELL_KERNELS, CellKernel, Feedback};
pub use figlet::FigFont;
pub use font::Font;
pub use render::{RenderOptions, render};
