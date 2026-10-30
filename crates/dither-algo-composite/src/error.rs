use dither_base::Cancelled;

use crate::PathError;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
    #[error("expected a {}×{} input, got {}×{}", expected.0, expected.1, actual.0, actual.1)]
    Size { expected: (u32, u32), actual: (u32, u32) },
    #[error("the two palettes use {0} different colors together; a palette holds at most 256")]
    TooManyColors(usize),
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("font: {0}")]
    Font(String),
}
