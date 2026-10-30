use dither_base::Cancelled;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
    #[error("expected a {}×{} input, got {}×{}", expected.0, expected.1, actual.0, actual.1)]
    Size { expected: (u32, u32), actual: (u32, u32) },
    #[error("{0}")]
    Invalid(String),
}
