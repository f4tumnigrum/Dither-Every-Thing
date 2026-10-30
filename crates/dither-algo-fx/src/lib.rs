//! Display simulation, CPU reference: upscaling and pixel grids, CRT, LCD and handhelds, LED,
//! e-ink, print, film and glitch looks, and palette cycling. The WGSL in `shaders/` must match.
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32.
//!
//! Every effect is a set of passes, each a function of output pixel coordinates over its inputs
//! ([`pixel::pass`]), written the way its fragment shader is: the same loads, the same formulas in
//! the same order, the same hash for noise. Each effect's parameters are one struct declared with
//! [`uniform!`], which is also the shader's uniform (`tests/wgsl.rs` holds the two to the same
//! layout). Parameters have an `IDENTITY` value under which the effect returns its input exactly.
//!
//! Stateful effects (phosphor persistence, LCD and e-ink ghosting) take a [`temporal::History`]:
//! the previous output, kept by the caller between frames.
//!
//! # Agreement with the GPU
//!
//! Integer work is exact on both: the coordinate hash, threshold codes, ordered tone dithering,
//! palette indices, block and row choices. Floating-point work uses the same operations in the
//! same order, but WGSL allows `exp`, `pow`, `sqrt` and division a few ULP of error and lets
//! compilers fuse multiply-adds, so display effects agree within 1e-4 in linear light, except where
//! that difference moves a pixel across a hard edge (a curved screen's border, a glitch offset
//! rounding the other way, a colour equidistant from two palette entries).

pub mod blur;
pub mod crt;
pub mod cycle;
pub mod eink;
pub mod film;
pub mod glitch;
pub mod grid;
pub mod lcd;
pub mod led;
pub mod ordered;
pub mod pixel;
pub mod print;
pub mod shaders;
pub mod temporal;
pub mod uniform;

pub use crt::{Crt, Mask, crt};
pub use cycle::{PaletteMap, Range, cycle, cycle_indexed, parse_ranges};
pub use eink::{Eink, eink};
pub use film::{Film, film};
pub use glitch::{Glitch, glitch};
pub use grid::{PixelGrid, Shape, Upscale, pixel_grid, upscale, upscale_plane};
pub use lcd::{Lcd, lcd};
pub use led::{Led, led};
pub use pixel::Rgba;
pub use print::{Print, print};
pub use temporal::History;
pub use uniform::{Seed, Uniform};
