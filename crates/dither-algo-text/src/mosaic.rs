//! Bit patterns of the mosaic characters: which sub-blocks of a cell each character fills.
//!
//! Every table numbers sub-blocks in reading order (left to right, then top to bottom) and bit `i`
//! is sub-block `i + 1` of the Unicode names (`BLOCK SEXTANT-135` has bits 0, 2 and 4), except
//! braille, whose dots go down the left column first as the braille standard numbers them.

/// Quadrants by bits: 0 upper left, 1 upper right, 2 lower left, 3 lower right.
pub const QUADRANTS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

/// The sextant (2×3) character for `bits`. Unicode 13 encodes the 60 patterns that had no
/// character from U+1FB00 in order of their bits, leaving out empty, full and the two half blocks.
pub fn sextant(bits: u8) -> char {
    match bits & 63 {
        0 => ' ',
        21 => '▌',
        42 => '▐',
        63 => '█',
        v => {
            let v = u32::from(v);
            let index = v - 1 - u32::from(v > 21) - u32::from(v > 42);
            char::from_u32(0x1fb00 + index).expect("in the sextant block")
        }
    }
}

/// The pattern of a sextant character, including the four it shares with other blocks.
pub fn sextant_bits(c: char) -> Option<u8> {
    match c {
        ' ' => Some(0),
        '▌' => Some(21),
        '▐' => Some(42),
        '█' => Some(63),
        _ => {
            let index = (c as u32).checked_sub(0x1fb00).filter(|&i| i < 60)?;
            let mut v = index + 1;
            if v >= 21 {
                v += 1;
            }
            if v >= 42 {
                v += 1;
            }
            Some(v as u8)
        }
    }
}

/// The 26 octant (2×4) patterns that Unicode 16 left out of U+1CD00–1CDE5 because an older
/// character already draws them: blank, the full block, halves, quadrants, quarter and three-quarter
/// blocks, and the eighth blocks of Unicode 16's own U+1CEA0 range.
const OCTANT_REUSED: [(u8, char); 26] = [
    (0, ' '),
    (1, '\u{1cea8}'),   // LEFT HALF UPPER ONE QUARTER BLOCK
    (2, '\u{1ceab}'),   // RIGHT HALF UPPER ONE QUARTER BLOCK
    (3, '\u{1fb82}'),   // UPPER ONE QUARTER BLOCK
    (5, '▘'),           // QUADRANT UPPER LEFT
    (10, '▝'),          // QUADRANT UPPER RIGHT
    (15, '▀'),          // UPPER HALF BLOCK
    (20, '\u{1fbe6}'),  // MIDDLE LEFT ONE QUARTER BLOCK
    (40, '\u{1fbe7}'),  // MIDDLE RIGHT ONE QUARTER BLOCK
    (63, '\u{1fb85}'),  // UPPER THREE QUARTERS BLOCK
    (64, '\u{1cea3}'),  // LEFT HALF LOWER ONE QUARTER BLOCK
    (80, '▖'),          // QUADRANT LOWER LEFT
    (85, '▌'),          // LEFT HALF BLOCK
    (90, '▞'),          // QUADRANT UPPER RIGHT AND LOWER LEFT
    (95, '▛'),          // QUADRANT UPPER LEFT AND UPPER RIGHT AND LOWER LEFT
    (128, '\u{1cea0}'), // RIGHT HALF LOWER ONE QUARTER BLOCK
    (160, '▗'),         // QUADRANT LOWER RIGHT
    (165, '▚'),         // QUADRANT UPPER LEFT AND LOWER RIGHT
    (170, '▐'),         // RIGHT HALF BLOCK
    (175, '▜'),         // QUADRANT UPPER LEFT AND UPPER RIGHT AND LOWER RIGHT
    (192, '▂'),         // LOWER ONE QUARTER BLOCK
    (240, '▄'),         // LOWER HALF BLOCK
    (245, '▙'),         // QUADRANT UPPER LEFT AND LOWER LEFT AND LOWER RIGHT
    (250, '▟'),         // QUADRANT UPPER RIGHT AND LOWER LEFT AND LOWER RIGHT
    (252, '▆'),         // LOWER THREE QUARTERS BLOCK
    (255, '█'),         // FULL BLOCK
];

const fn octant_table() -> [char; 256] {
    let mut table = [' '; 256];
    let mut next = 0x1cd00;
    let mut reused = 0;
    let mut v = 0;
    while v < 256 {
        if reused < OCTANT_REUSED.len() && OCTANT_REUSED[reused].0 as usize == v {
            table[v] = OCTANT_REUSED[reused].1;
            reused += 1;
        } else {
            table[v] = match char::from_u32(next) {
                Some(c) => c,
                None => ' ',
            };
            next += 1;
        }
        v += 1;
    }
    table
}

/// Octants by bits: bit `i` is the sub-block in column `i % 2`, row `i / 2` of a 2×4 cell.
pub const OCTANTS: [char; 256] = octant_table();

pub fn octant(bits: u8) -> char {
    OCTANTS[usize::from(bits)]
}

/// The octant pattern a character draws, for the 256 characters of [`OCTANTS`].
pub fn octant_bits(c: char) -> Option<u8> {
    let cp = c as u32;
    if (0x1cd00..=0x1cde5).contains(&cp) {
        let mut rank = cp - 0x1cd00;
        // The nth pattern not reused.
        for v in 0..=255u8 {
            if OCTANT_REUSED.iter().any(|&(r, _)| r == v) {
                continue;
            }
            if rank == 0 {
                return Some(v);
            }
            rank -= 1;
        }
        return None;
    }
    OCTANT_REUSED.iter().find(|&&(_, r)| r == c).map(|&(v, _)| v)
}

/// The braille bit for the dot in column `col` (0–1) and row `row` (0–3), as §9.4 tabulates it:
/// dots 1–3 down the left column, 4–6 down the right, then 7 and 8 along the bottom.
pub const fn braille_bit(col: u32, row: u32) -> u8 {
    match (col, row) {
        (0, 0) => 0x01,
        (0, 1) => 0x02,
        (0, 2) => 0x04,
        (1, 0) => 0x08,
        (1, 1) => 0x10,
        (1, 2) => 0x20,
        (0, 3) => 0x40,
        (1, 3) => 0x80,
        _ => 0,
    }
}

pub fn braille(bits: u8) -> char {
    char::from_u32(0x2800 + u32::from(bits)).expect("in the braille block")
}

pub fn braille_bits(c: char) -> Option<u8> {
    (c as u32).checked_sub(0x2800).filter(|&v| v < 256).map(|v| v as u8)
}

/// Separated (teletext) quadrants U+1CC21–1CC2F, by the bits of [`QUADRANTS`]; 0 is a space.
pub fn separated_quadrant(bits: u8) -> char {
    match bits & 15 {
        0 => ' ',
        v => char::from_u32(0x1cc20 + u32::from(v)).expect("in the block"),
    }
}

/// Separated (teletext) sextants U+1CE51–1CE8F, by the bits of [`sextant`]; 0 is a space.
pub fn separated_sextant(bits: u8) -> char {
    match bits & 63 {
        0 => ' ',
        v => char::from_u32(0x1ce50 + u32::from(v)).expect("in the block"),
    }
}

/// Which sub-blocks a mosaic character fills, on its own grid: `(columns, rows, bits, separated)`.
pub fn pattern(c: char) -> Option<(u32, u32, u8, bool)> {
    let cp = c as u32;
    if let Some(i) = QUADRANTS.iter().position(|&q| q == c).filter(|_| c != ' ') {
        return Some((2, 2, i as u8, false));
    }
    if (0x1fb00..=0x1fb3b).contains(&cp) {
        return sextant_bits(c).map(|b| (2, 3, b, false));
    }
    if (0x1cd00..=0x1cde5).contains(&cp) {
        return octant_bits(c).map(|b| (2, 4, b, false));
    }
    if (0x1cc21..=0x1cc2f).contains(&cp) {
        return Some((2, 2, (cp - 0x1cc20) as u8, true));
    }
    if (0x1ce51..=0x1ce8f).contains(&cp) {
        return Some((2, 3, (cp - 0x1ce50) as u8, true));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sextants_round_trip() {
        for bits in 0..64u8 {
            assert_eq!(sextant_bits(sextant(bits)), Some(bits), "{bits}");
        }
        assert_eq!(sextant(1), '\u{1fb00}');
        assert_eq!(sextant(62), '\u{1fb3b}');
    }

    #[test]
    fn octants_round_trip_and_fill_the_block() {
        for bits in 0..=255u8 {
            assert_eq!(octant_bits(octant(bits)), Some(bits), "{bits}");
        }
        // The last of the block, OCTANT-2345678, is every sub-block but the first.
        assert_eq!(octant(0xfe), '\u{1cde5}');
        assert_eq!(octant(0b100), '\u{1cd00}');
        let new = OCTANTS
            .iter()
            .filter(|c| (0x1cd00..=0x1cde5).contains(&(**c as u32)))
            .count();
        assert_eq!(new, 230);
    }

    #[test]
    fn braille_follows_the_table() {
        let mut all = 0u8;
        for col in 0..2 {
            for row in 0..4 {
                all |= braille_bit(col, row);
            }
        }
        assert_eq!(all, 0xff);
        assert_eq!(braille(braille_bit(0, 3) | braille_bit(1, 0)), '⡈');
    }
}
