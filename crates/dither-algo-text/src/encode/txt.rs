//! Plain UTF-8 text.

use dither_base::CharGrid;

use super::{LineEnding, drawn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TxtOptions {
    pub line_ending: LineEnding,
    /// Drop spaces at the ends of lines.
    pub trim: bool,
}

/// The characters, a line per row, each line ended.
pub fn write(grid: &CharGrid, options: &TxtOptions) -> Vec<u8> {
    let mut out = String::with_capacity(grid.cells.len() + grid.rows as usize * 2);
    for r in 0..grid.rows {
        let start = out.len();
        for (_, cell) in drawn(grid.row(r)) {
            out.push(cell.char());
        }
        if options.trim {
            let kept = out[start..].trim_end_matches([' ', '\u{3000}']).len();
            out.truncate(start + kept);
        }
        out.push_str(options.line_ending.as_str());
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use dither_base::{Cell, cell_flags};

    use super::*;

    #[test]
    fn wide_characters_are_written_once() {
        let mut grid = CharGrid::new(4, 1, (8, 16), 0);
        grid.set(0, 0, Cell::new('a', 0, 0));
        grid.set(
            1,
            0,
            Cell {
                ch: '中' as u32 | cell_flags::WIDE,
                fg: 0,
                bg: 0,
            },
        );
        grid.set(
            2,
            0,
            Cell {
                ch: '中' as u32 | cell_flags::CONTINUATION,
                fg: 0,
                bg: 0,
            },
        );
        let text = write(
            &grid,
            &TxtOptions {
                trim: true,
                ..TxtOptions::default()
            },
        );
        assert_eq!(String::from_utf8(text).unwrap(), "a中\n");
        let crlf = write(
            &grid,
            &TxtOptions {
                line_ending: LineEnding::CrLf,
                trim: false,
            },
        );
        assert_eq!(String::from_utf8(crlf).unwrap(), "a中 \r\n");
    }
}
