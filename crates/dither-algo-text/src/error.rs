use dither_base::Cancelled;

/// What can go wrong building atlases, parsing fonts and text formats, or matching.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("font: {0}")]
    Font(String),
    #[error("{0} fonts are not supported; convert the font to TTF, OTF, BDF or PSF")]
    UnsupportedFont(&'static str),
    #[error("none of the characters can be drawn: no procedural shape and not in the font")]
    EmptyAtlas,
    #[error("a cell needs a size from 1×1 to 256×256 pixels, not {0}×{1}")]
    CellSize(u32, u32),
    #[error("FIGlet font, line {line}: {problem}")]
    Figlet { line: usize, problem: String },
    #[error("HTML: {0}")]
    Html(String),
    #[error("the target is {got:?} pixels; {cols}×{rows} cells of {cell:?} need {want:?}")]
    TargetSize {
        got: (u32, u32),
        want: (u32, u32),
        cols: u32,
        rows: u32,
        cell: (u32, u32),
    },
    #[error("cancelled")]
    Cancelled,
}

impl From<Cancelled> for Error {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}
