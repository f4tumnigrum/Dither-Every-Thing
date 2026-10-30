//! Character grids to bytes and back (§11.4): plain text, terminal ANSI, `.ans` art with SAUCE,
//! HTML and SVG. Everything returns bytes; writing files is for the layers above.

pub mod ans;
pub mod ansi;
pub mod html;
pub mod svg;
pub mod txt;

use dither_base::{Cell, CharGrid, cell_flags};
use dither_color::{Rgb8, linear_to_oklab};

/// How lines end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// The cells that start a character: all but the second halves of wide ones.
pub(crate) fn drawn(row: &[Cell]) -> impl Iterator<Item = (usize, &Cell)> {
    row.iter()
        .enumerate()
        .filter(|(i, c)| !(c.has(cell_flags::CONTINUATION) && *i > 0))
}

/// The cell's colours as RGB, through `table` when indexed.
pub(crate) fn colors(cell: &Cell, table: &[u32; 256]) -> (Rgb8, Rgb8) {
    let indexed = cell.has(cell_flags::INDEXED);
    (
        crate::color::resolve(cell.fg, indexed, table),
        crate::color::resolve(cell.bg, indexed, table),
    )
}

/// The index of the colour of `table[..count]` closest to `c` in OKLab.
pub(crate) fn nearest(c: Rgb8, table: &[u32], count: usize) -> u8 {
    let target = linear_to_oklab(c.linear());
    let mut best = (0usize, f32::INFINITY);
    for (i, &t) in table.iter().take(count).enumerate() {
        let p = linear_to_oklab(Rgb8::from_u32(t).linear());
        let d = (0..3).map(|k| (p[k] - target[k]) * (p[k] - target[k])).sum::<f32>();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0 as u8
}

/// Places `text` on a grid row by row, wide characters taking two cells, as importers do.
pub(crate) fn put(grid: &mut CharGrid, col: u32, row: u32, c: char, mut cell: Cell) -> u32 {
    if col >= grid.cols || row >= grid.rows {
        return 1;
    }
    cell.ch = (cell.ch & !cell_flags::CODEPOINT) | c as u32;
    if crate::charset::is_wide(c) && col + 1 < grid.cols {
        cell.ch |= cell_flags::WIDE;
        grid.set(col, row, cell);
        grid.set(
            col + 1,
            row,
            Cell {
                ch: (cell.ch & !cell_flags::WIDE) | cell_flags::CONTINUATION,
                ..cell
            },
        );
        2
    } else {
        grid.set(col, row, cell);
        1
    }
}
