//! Time for measurements only. L0–L2 never read the system clock (`Instant::now` panics on
//! `wasm32-unknown-unknown`); hosts pass one in.

/// Milliseconds from an arbitrary start.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> f64;
}

/// A clock that never moves, for tests and hosts that do not measure.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoClock;

impl Clock for NoClock {
    fn now_ms(&self) -> f64 {
        0.0
    }
}
