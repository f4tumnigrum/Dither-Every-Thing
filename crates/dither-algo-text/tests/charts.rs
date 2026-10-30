//! The mosaic and braille tables against the Unicode code charts: each character's name lists the
//! cells it fills, and the tables and the procedural glyphs must agree with it.

mod unicode_names;

use dither_algo_text::mosaic::{
    OCTANTS, braille, braille_bit, braille_bits, octant, octant_bits, separated_quadrant, separated_sextant, sextant,
};
use dither_algo_text::procedural;
use unicode_names::{BRAILLE, OCTANTS as OCTANT_NAMES, SEPARATED_QUADRANTS, SEPARATED_SEXTANTS, SEXTANTS};

/// Cell numbers of a name (`"1357"`) as bits, cell 1 in bit 0.
fn cells(digits: &str) -> u8 {
    digits.bytes().fold(0, |bits, d| bits | 1 << (d - b'1'))
}

#[test]
fn octants_match_their_names() {
    assert_eq!(OCTANT_NAMES.len(), 230);
    for &(cp, digits) in OCTANT_NAMES {
        let c = char::from_u32(cp).unwrap();
        let bits = cells(digits);
        assert_eq!(octant(bits), c, "OCTANT-{digits}");
        assert_eq!(octant_bits(c), Some(bits), "U+{cp:X}");
    }
    // The other 26 patterns reuse older characters; every pattern has exactly one.
    let mut seen = std::collections::HashSet::new();
    for (bits, &c) in OCTANTS.iter().enumerate() {
        assert!(seen.insert(c), "{c:?} twice");
        assert_eq!(octant_bits(c), Some(bits as u8));
    }
}

#[test]
fn octant_numbering_is_by_rows() {
    // The Unicode octant cells are numbered left to right, then down: 1 2 / 3 4 / 5 6 / 7 8.
    // Draw each single-cell octant and check where its ink is.
    for (digits, col, row) in [("3", 0, 1), ("4", 1, 1), ("5", 0, 2), ("6", 1, 2)] {
        let bits = cells(digits);
        let c = octant(bits);
        let cov = procedural::shape(c, 8, 16).unwrap().coverage(8, 16);
        let (x, y) = (col * 4 + 2, row * 4 + 2);
        assert_eq!(cov[y * 8 + x], 1.0, "OCTANT-{digits}");
        assert!((cov.iter().sum::<f32>() - 16.0).abs() < 1e-4);
    }
}

#[test]
fn sextants_match_their_names() {
    assert_eq!(SEXTANTS.len(), 60);
    for &(cp, digits) in SEXTANTS {
        assert_eq!(sextant(cells(digits)), char::from_u32(cp).unwrap(), "SEXTANT-{digits}");
    }
    for &(cp, digits) in SEPARATED_SEXTANTS {
        assert_eq!(separated_sextant(cells(digits)), char::from_u32(cp).unwrap());
    }
    for &(cp, digits) in SEPARATED_QUADRANTS {
        assert_eq!(separated_quadrant(cells(digits)), char::from_u32(cp).unwrap());
    }
}

#[test]
fn braille_matches_its_names_and_the_design_table() {
    assert_eq!(BRAILLE.len(), 255);
    // Dots 1–8 at (column, row): 1 (0,0), 2 (0,1), 3 (0,2), 4 (1,0), 5 (1,1), 6 (1,2), 7 (0,3), 8 (1,3).
    let positions = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)];
    for &(cp, digits) in BRAILLE {
        let c = char::from_u32(cp).unwrap();
        let mut bits = 0;
        for d in digits.bytes() {
            let (col, row) = positions[usize::from(d - b'1')];
            bits |= braille_bit(col, row);
        }
        assert_eq!(braille(bits), c, "DOTS-{digits}");
        assert_eq!(braille_bits(c), Some(bits));
    }
    // And the glyphs put their dots there.
    let c = braille(braille_bit(1, 3));
    let cov = procedural::shape(c, 8, 16).unwrap().coverage(8, 16);
    assert!(cov[14 * 8 + 6] > 0.5 && cov[2 * 8 + 2] == 0.0);
}
