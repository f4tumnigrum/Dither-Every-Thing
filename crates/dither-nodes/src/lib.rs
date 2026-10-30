//! L2: the built-in nodes. Each family wraps its L1 crate; [`builtins`] registers them all.
//!
//! Nodes are plain values registered by explicit calls, so the same registry builds on every
//! target, and plugins register theirs the same way.

pub mod analysis;
pub mod common;
pub mod composite;
pub mod convert;
pub mod filter;
pub mod fx;
pub mod halftone;
pub mod palette;
pub mod print;
pub mod signal;
pub mod source;
pub mod testing;
pub mod text;
pub mod tone;
pub mod vector;

use dither_graph::{Registry, RegistryError};

/// Registers every built-in node in `r`.
pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    source::register(r)?;
    convert::register(r)?;
    tone::register(r)?;
    filter::register(r)?;
    palette::register(r)?;
    halftone::register(r)?;
    print::register(r)?;
    vector::register(r)?;
    text::register(r)?;
    composite::register(r)?;
    fx::register(r)?;
    signal::register(r)?;
    analysis::register(r)?;
    Ok(())
}

/// A registry with every built-in node.
pub fn builtins() -> Registry {
    let mut r = Registry::new();
    register(&mut r).expect("built-in nodes are valid");
    r
}
