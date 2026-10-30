//! L1: dithering. Pure functions from buffers and parameters to palette indices.
//!
//! Two kinds of input:
//! - **tone**: one plane of tones in a [`Space`](dither_color::Space), quantized against a
//!   [`ToneRamp`] (the palette ordered by tone). Duotones and gray ramps take this path.
//! - **color**: three planes of coordinates in a space, quantized by [`Nearest`](dither_color::Nearest).
//!
//! Ordered methods compare 16-bit fixed-point values, so tone results are bit-exact on every
//! platform and can match a GPU exactly. Every threshold map is indexed by absolute coordinates, so a
//! tile dithered at its origin equals the same region of the whole image.

mod blue_noise;
mod catalog;
mod channels;
mod dbs;
mod diffusion;
mod dot_diffusion;
mod kernel;
mod map;
mod method;
mod mixing;
mod ordered;
mod pattern;
mod quant;
mod riemersma;
mod temporal;
mod threshold;
mod tone;
mod variable;
mod wavefront;

pub use blue_noise::blue_noise;
pub use catalog::{ALGORITHMS, Algorithm, Family, Options, method};
pub use channels::{ChannelModel, Channels, channels, inks};
pub use dbs::{Dbs, dbs};
pub use diffusion::{Diffusion, Modulation, Schedule};
pub use dot_diffusion::{DotDiffusion, KNUTH};
pub use kernel::{KERNELS, Kernel, KernelError, Tap};
pub use map::{LineScreen, Map, Mask, Matrix, Spot};
pub use method::{Error, Method, Quantize, diffuse, dither};
pub use mixing::{Mix, Mixing, mix};
pub use pattern::{Patterns, pattern};
pub use riemersma::Riemersma;
pub use temporal::{Stability, flicker, hysteresis, stable_diffusion};
pub use threshold::{Adaptive, Local, adaptive_threshold, classify, otsu};
pub use tone::ToneRamp;
pub use variable::{Coefficients, Variable};
