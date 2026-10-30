//! L3: the engine. One [`Engine`] holds what every window shares (node types, the result cache,
//! asset contents, expressions, the thread pool); each window talks to it through a session that
//! speaks the [`protocol`].
//!
//! - [`session::Core`] is a session as a state machine with no I/O around the graph's
//!   [`dither_graph::Coordinator`]: control messages and asset bytes in, messages, frames and
//!   jobs out.
//! - [`native::Session`] drives one on a thread of its own with jobs on a rayon pool (desktop).
//! - [`frame`] encodes node outputs as frames; [`assets`] keeps asset bytes and decoded images;
//!   [`expr`] evaluates parameter expressions in a Rhai sandbox.
//!
//! [`Recipe`] and [`render`], the fixed chain from before the graph, stay for the CLI.

pub mod assets;
mod engine;
pub mod expr;
pub mod frame;
#[cfg(feature = "native")]
pub mod native;
pub mod protocol;
mod recipe;
pub mod session;

pub use engine::{Engine, Options, VERSION};
pub use recipe::{Error, Mode, Recipe, Rendered, Stage, render};
