//! Hand edits kept on top of quantized results: palette indices for pixels, characters for cells.
//! Stored as blob assets in a small binary format so large edits stay out of the document JSON.

use dither_base::{Bitmap1, Cell, CharGrid, cell_flags};
use dither_color::Indexed;

const PIXELS: &[u8; 4] = b"DOVP";
const CELLS: &[u8; 4] = b"DOVC";

/// Edits to a node's output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Edits {
    #[default]
    None,
    /// `(x, y, palette index)` in working-resolution pixels.
    Pixels(Vec<(u32, u32, u16)>),
    /// `(column, row, cell)`.
    Cells(Vec<(u32, u32, Cell)>),
}

impl Edits {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::None => {}
            Self::Pixels(p) => {
                out.extend_from_slice(PIXELS);
                out.extend_from_slice(&(p.len() as u32).to_le_bytes());
                for (x, y, i) in p {
                    out.extend_from_slice(&x.to_le_bytes());
                    out.extend_from_slice(&y.to_le_bytes());
                    out.extend_from_slice(&i.to_le_bytes());
                }
            }
            Self::Cells(c) => {
                out.extend_from_slice(CELLS);
                out.extend_from_slice(&(c.len() as u32).to_le_bytes());
                for (col, row, cell) in c {
                    for v in [*col, *row, cell.ch, cell.fg, cell.bg] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() {
            return Ok(Self::None);
        }
        let (Some(magic), Some(count)) = (bytes.get(..4), bytes.get(4..8)) else {
            return Err("truncated edits".into());
        };
        let count = u32::from_le_bytes(count.try_into().expect("four bytes")) as usize;
        let body = &bytes[8..];
        let u32_at =
            |chunk: &[u8], i: usize| u32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().expect("four bytes"));
        match magic {
            m if m == PIXELS => {
                if body.len() != count * 10 {
                    return Err("pixel edits of the wrong length".into());
                }
                Ok(Self::Pixels(
                    body.as_chunks::<10>()
                        .0
                        .iter()
                        .map(|c| (u32_at(c, 0), u32_at(c, 1), u16::from_le_bytes([c[8], c[9]])))
                        .collect(),
                ))
            }
            m if m == CELLS => {
                if body.len() != count * 20 {
                    return Err("cell edits of the wrong length".into());
                }
                Ok(Self::Cells(
                    body.as_chunks::<20>()
                        .0
                        .iter()
                        .map(|c| {
                            let cell = Cell {
                                ch: u32_at(c, 2) | cell_flags::OVERRIDDEN,
                                fg: u32_at(c, 3),
                                bg: u32_at(c, 4),
                            };
                            (u32_at(c, 0), u32_at(c, 1), cell)
                        })
                        .collect(),
                ))
            }
            _ => Err("not an edits blob".into()),
        }
    }

    /// Applies pixel edits inside the image and palette; others are skipped.
    pub fn apply_indexed(&self, image: &Indexed) -> Indexed {
        let Self::Pixels(edits) = self else {
            return image.clone();
        };
        let (mut indices, palette) = image.clone().into_parts();
        for &(x, y, i) in edits {
            if x < indices.width() && y < indices.height() && usize::from(i) < palette.len() {
                indices.set(x, y, i as u8);
            }
        }
        Indexed::new(indices, palette)
    }

    pub fn apply_bitmap(&self, bits: &Bitmap1) -> Bitmap1 {
        let mut out = bits.clone();
        if let Self::Pixels(edits) = self {
            for &(x, y, i) in edits {
                if x < out.width() && y < out.height() && i < 2 {
                    out.set(x, y, i == 1);
                }
            }
        }
        out
    }

    pub fn apply_grid(&self, grid: &CharGrid) -> CharGrid {
        let mut out = grid.clone();
        if let Self::Cells(edits) = self {
            for &(col, row, cell) in edits {
                if col < out.cols && row < out.rows {
                    out.set(col, row, cell);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_round_trip() {
        let pixels = Edits::Pixels(vec![(1, 2, 3), (40, 50, 255)]);
        assert_eq!(Edits::decode(&pixels.encode()).unwrap(), pixels);
        let cells = Edits::Cells(vec![(
            1,
            1,
            Cell {
                ch: 'x' as u32 | cell_flags::OVERRIDDEN,
                fg: 1,
                bg: 2,
            },
        )]);
        assert_eq!(Edits::decode(&cells.encode()).unwrap(), cells);
        assert!(Edits::decode(b"nope0000").is_err());
    }
}
