//! How much of a palette or a character set a result uses.

use std::collections::BTreeMap;

use dither_base::{CharGrid, cell_flags};
use dither_color::Indexed;

/// The number of pixels of each palette entry, in palette order.
pub fn palette_usage(image: &Indexed) -> Vec<u64> {
    let mut counts = vec![0u64; image.palette().len()];
    for &i in image.indices().as_slice() {
        counts[usize::from(i)] += 1;
    }
    counts
}

/// Which characters a grid uses and how evenly.
#[derive(Debug, Clone, PartialEq)]
pub struct CharUsage {
    /// Each character used and its number of cells, most used first (ties by code point).
    pub counts: Vec<(char, u64)>,
    /// Cells counted: every cell but the second halves of wide characters.
    pub cells: u64,
    /// Shannon entropy of the character distribution, in bits per cell (Shannon, 1948): 0 when one
    /// character fills the grid, `log2(n)` when `n` characters are used equally.
    pub entropy: f64,
}

impl CharUsage {
    /// The entropy divided by its largest possible value for the characters used, `0..=1`; 0 with
    /// fewer than two characters.
    pub fn evenness(&self) -> f64 {
        let n = self.counts.len();
        if n < 2 { 0.0 } else { self.entropy / (n as f64).log2() }
    }
}

/// Counts the characters of `grid`, ignoring style flags.
pub fn char_usage(grid: &CharGrid) -> CharUsage {
    let mut by_char: BTreeMap<char, u64> = BTreeMap::new();
    let mut cells = 0u64;
    for cell in &grid.cells {
        if cell.has(cell_flags::CONTINUATION) {
            continue;
        }
        *by_char.entry(cell.char()).or_default() += 1;
        cells += 1;
    }
    let mut counts: Vec<(char, u64)> = by_char.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    // Summed in that fixed order, so the bits do not depend on anything else.
    let entropy = if cells == 0 {
        0.0
    } else {
        let total = cells as f64;
        -counts
            .iter()
            .map(|&(_, n)| {
                let p = n as f64 / total;
                p * libm::log2(p)
            })
            .sum::<f64>()
    };
    CharUsage {
        counts,
        cells,
        entropy: entropy.max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Cell, Plane};
    use dither_color::Palette;

    #[test]
    fn palette_counts() {
        let image = Indexed::new(Plane::from_fn(4, 3, |x, _| u8::from(x == 3) * 2), Palette::gray(4));
        assert_eq!(palette_usage(&image), [9, 0, 3, 0]);
    }

    #[test]
    fn entropy_of_known_distributions() {
        let mut grid = CharGrid::new(4, 2, (8, 16), 0);
        let one = char_usage(&grid);
        assert_eq!(one.counts, [(' ', 8)]);
        assert_eq!(one.entropy, 0.0);
        for (i, c) in "abcdabcd".chars().enumerate() {
            grid.cells[i] = Cell::new(c, 0, 0);
        }
        let four = char_usage(&grid);
        assert!((four.entropy - 2.0).abs() < 1e-12);
        assert!((four.evenness() - 1.0).abs() < 1e-12);
        // Wide characters count once, and flags do not make a new character.
        grid.cells[0] = Cell {
            ch: '漢' as u32 | cell_flags::WIDE | cell_flags::BOLD,
            fg: 0,
            bg: 0,
        };
        grid.cells[1] = Cell {
            ch: cell_flags::CONTINUATION,
            fg: 0,
            bg: 0,
        };
        let wide = char_usage(&grid);
        assert_eq!(wide.cells, 7);
        assert!(wide.counts.contains(&('漢', 1)));
    }
}
