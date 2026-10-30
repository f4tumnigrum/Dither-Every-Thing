//! The values nodes pass besides images: results that keep their meaning (which palette entry,
//! which character, which pen stroke) so later stages and exports need not guess it back from pixels.

use crate::Plane;

/// A two-color image packed eight pixels to a byte, most significant bit first, each row starting
/// on a byte. The fast path for two-color palettes: PBM, 1-bit BMP, PNG and TIFF store it as is,
/// and braille packs straight from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bitmap1 {
    width: u32,
    height: u32,
    stride: usize,
    bits: Vec<u8>,
}

impl Bitmap1 {
    pub fn new(width: u32, height: u32) -> Self {
        let stride = (width as usize).div_ceil(8);
        Self {
            width,
            height,
            stride,
            bits: vec![0; stride * height as usize],
        }
    }

    /// Packs `plane`, where any value but 0 is set.
    pub fn from_plane(plane: &Plane<u8>) -> Self {
        let mut out = Self::new(plane.width(), plane.height());
        for (y, row) in plane.rows().enumerate() {
            let packed = &mut out.bits[y * out.stride..(y + 1) * out.stride];
            for (x, &v) in row.iter().enumerate() {
                packed[x / 8] |= u8::from(v != 0) << (7 - x % 8);
            }
        }
        out
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes per row.
    pub fn stride(&self) -> usize {
        self.stride
    }

    pub fn bits(&self) -> &[u8] {
        &self.bits
    }

    pub fn get(&self, x: u32, y: u32) -> bool {
        let byte = self.bits[y as usize * self.stride + x as usize / 8];
        byte >> (7 - x % 8) & 1 == 1
    }

    pub fn set(&mut self, x: u32, y: u32, on: bool) {
        let byte = &mut self.bits[y as usize * self.stride + x as usize / 8];
        let mask = 1 << (7 - x % 8);
        if on {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    /// One byte per pixel, 0 or 1.
    pub fn to_plane(&self) -> Plane<u8> {
        Plane::from_fn(self.width, self.height, |x, y| u8::from(self.get(x, y)))
    }
}

/// Flags in the top 11 bits of [`Cell::ch`].
pub mod cell_flags {
    pub const BOLD: u32 = 1 << 21;
    /// The first cell of a full-width character.
    pub const WIDE: u32 = 1 << 22;
    /// The second cell of a full-width character, drawn by the cell before.
    pub const CONTINUATION: u32 = 1 << 23;
    /// Set by a character override rather than by the matcher.
    pub const OVERRIDDEN: u32 = 1 << 24;
    pub const BLINK: u32 = 1 << 25;
    /// The colors are palette indices rather than `0xRRGGBB`.
    pub const INDEXED: u32 = 1 << 26;
    pub const CODEPOINT: u32 = (1 << 21) - 1;
}

/// One character cell: 12 bytes, sent to the display as is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(C)]
pub struct Cell {
    /// The code point in the low 21 bits, [`cell_flags`] above.
    pub ch: u32,
    /// `0xRRGGBB`, or a palette index with [`cell_flags::INDEXED`].
    pub fg: u32,
    pub bg: u32,
}

impl Cell {
    pub fn new(c: char, fg: u32, bg: u32) -> Self {
        Self { ch: c as u32, fg, bg }
    }

    pub fn char(&self) -> char {
        char::from_u32(self.ch & cell_flags::CODEPOINT).unwrap_or('\u{fffd}')
    }

    pub fn has(&self, flag: u32) -> bool {
        self.ch & flag != 0
    }
}

/// A grid of character cells, the result of ASCII and other text quantizers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CharGrid {
    pub cols: u32,
    pub rows: u32,
    /// Pixel size of a cell in the atlas the grid was matched against.
    pub cell: (u32, u32),
    pub cells: Vec<Cell>,
    /// Identifies the glyph atlas that draws the grid, so the display and exports draw the same.
    pub atlas: u64,
}

impl CharGrid {
    pub fn new(cols: u32, rows: u32, cell: (u32, u32), atlas: u64) -> Self {
        Self {
            cols,
            rows,
            cell,
            cells: vec![Cell::new(' ', 0xffffff, 0); cols as usize * rows as usize],
            atlas,
        }
    }

    pub fn get(&self, col: u32, row: u32) -> Cell {
        self.cells[row as usize * self.cols as usize + col as usize]
    }

    pub fn set(&mut self, col: u32, row: u32, cell: Cell) {
        self.cells[row as usize * self.cols as usize + col as usize] = cell;
    }

    pub fn row(&self, row: u32) -> &[Cell] {
        let start = row as usize * self.cols as usize;
        &self.cells[start..start + self.cols as usize]
    }

    /// The cells as little-endian bytes, 12 per cell.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.cells
            .iter()
            .flat_map(|c| [c.ch.to_le_bytes(), c.fg.to_le_bytes(), c.bg.to_le_bytes()])
            .flatten()
            .collect()
    }
}

/// Coverage bitmaps for a set of characters at one cell size: what text matchers compare cells with
/// and what the display draws grids with.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphAtlas {
    /// Cell size in pixels.
    pub cell: (u32, u32),
    pub chars: Vec<char>,
    /// Per glyph, `cell.0 × cell.1` coverages from 0 (background) to 1 (ink), row by row.
    pub coverage: Vec<Vec<f32>>,
    /// Whether each glyph takes two cells.
    pub wide: Vec<bool>,
    /// A content hash, which [`CharGrid::atlas`] refers to.
    pub id: u64,
}

impl GlyphAtlas {
    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The mean coverage of each glyph.
    pub fn densities(&self) -> Vec<f32> {
        self.coverage
            .iter()
            .map(|c| c.iter().sum::<f32>() / c.len().max(1) as f32)
            .collect()
    }
}

/// A stipple, dot or mosaic tile position.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    /// A palette index or pen.
    pub color: u16,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PointSet {
    pub width: f32,
    pub height: f32,
    pub points: Vec<Point>,
}

/// A polyline, in composition pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Path {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
    /// Index into [`PathSet::layers`].
    pub layer: u16,
    /// Stroke width, or 0 for the pen's own width.
    pub width: f32,
}

/// A pen or ink: one layer of a plot, one plate of a print.
#[derive(Debug, Clone, PartialEq)]
pub struct PenLayer {
    pub name: String,
    /// `0xRRGGBB`.
    pub color: u32,
    /// Stroke width in composition pixels.
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PathSet {
    pub width: f32,
    pub height: f32,
    pub paths: Vec<Path>,
    pub layers: Vec<PenLayer>,
}

impl PathSet {
    /// The total drawn length.
    pub fn length(&self) -> f64 {
        self.paths
            .iter()
            .map(|p| {
                let mut total: f64 = p
                    .points
                    .windows(2)
                    .map(|w| f64::from((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])))
                    .sum();
                if p.closed
                    && let (Some(a), Some(b)) = (p.points.first(), p.points.last())
                {
                    total += f64::from((a[0] - b[0]).hypot(a[1] - b[1]));
                }
                total
            })
            .sum()
    }
}

/// A tileable threshold map for ordered dithering, in 16-bit fixed point: a pixel quantized to
/// `u16` goes up a level when it reaches the threshold at its position modulo the map size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThresholdMap {
    pub thresholds: Plane<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmaps_pack_most_significant_bit_first() {
        let plane = Plane::from_fn(10, 2, |x, y| u8::from((x + y) % 3 == 0));
        let bits = Bitmap1::from_plane(&plane);
        assert_eq!(bits.stride(), 2);
        assert_eq!(bits.bits()[0], 0b1001_0010);
        assert_eq!(bits.to_plane(), plane);
    }

    #[test]
    fn cells_are_twelve_bytes() {
        assert_eq!(size_of::<Cell>(), 12);
        let mut grid = CharGrid::new(2, 1, (8, 16), 7);
        grid.set(1, 0, Cell::new('█', 0x112233, 0));
        assert_eq!(grid.get(1, 0).char(), '█');
        assert_eq!(grid.to_bytes().len(), 24);
    }

    #[test]
    fn path_length_closes_loops() {
        let set = PathSet {
            paths: vec![Path {
                points: vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]],
                closed: true,
                ..Path::default()
            }],
            ..PathSet::default()
        };
        assert!((set.length() - 12.0).abs() < 1e-9);
    }
}
