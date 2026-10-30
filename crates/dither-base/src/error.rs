use crate::Cancelled;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{actual} elements do not fill a {width}×{height} buffer")]
    Size { width: u32, height: u32, actual: usize },
    #[error("a {width}×{height} buffer is too large")]
    TooLarge { width: u32, height: u32 },
    #[error("planes of different sizes")]
    Mismatch,
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
}
