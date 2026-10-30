//! Character sets: which characters an atlas offers the matcher.

use crate::{cp437, mosaic};

/// A named set of characters, or the user's own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Charset {
    /// The 95 printable ASCII characters.
    Ascii,
    /// The user's characters, in their order, repeats dropped.
    Custom(String),
    /// Code page 437: shades, box drawing, blocks, Latin and Greek letters, as in ANSI art.
    Cp437,
    /// Space, ░ ▒ ▓ █.
    Shades,
    /// Space, ▀ ▄ ▌ ▐ █: two colors at twice the resolution either way.
    Half,
    /// The 16 quadrant patterns (2×2).
    Quadrants,
    /// The 64 sextant patterns (2×3), U+1FB00–1FB3B and the four they share.
    Sextants,
    /// The 256 octant patterns (2×4), Unicode 16.
    Octants,
    /// The 256 braille patterns (2×4 dots), U+2800–28FF.
    Braille,
    /// Box drawing, U+2500–257F.
    Box,
    /// Directional strokes for edges: `- | / \ _` and a space.
    Edges,
    /// Block elements U+2580–259F.
    Blocks,
    /// Teletext and Videotex mosaics: contiguous and separated sextants.
    Teletext,
    /// The ZX81's graphics (quadrants and half shades) with its letters, digits and signs.
    Zx81,
    /// The geometric graphics of Commodore PETSCII as Unicode (lines, eighths, quadrants, shades,
    /// triangles), with ASCII. Drawn from their shapes, not from the C64 character ROM.
    Petscii,
    /// The geometric graphics of Atari ATASCII as Unicode, with ASCII. Not from the Atari ROM.
    Atascii,
    /// Hiragana and katakana, full width.
    Kana,
    /// Kana, full-width forms and CJK unified ideographs U+4E00–9FFF, as far as the font has them.
    Cjk,
}

/// `(name, label)` of every built-in set, for parameter choices.
pub const CHARSETS: &[(&str, &str)] = &[
    ("ascii", "ASCII"),
    ("custom", "Custom"),
    ("cp437", "Code page 437"),
    ("shades", "Shades ░▒▓█"),
    ("half", "Half blocks"),
    ("quadrants", "Quadrants"),
    ("sextants", "Sextants"),
    ("octants", "Octants"),
    ("braille", "Braille"),
    ("box", "Box drawing"),
    ("edges", "Edge strokes"),
    ("blocks", "Block elements"),
    ("teletext", "Teletext mosaics"),
    ("zx81", "ZX81"),
    ("petscii", "PETSCII graphics"),
    ("atascii", "ATASCII graphics"),
    ("kana", "Kana"),
    ("cjk", "CJK"),
];

impl Charset {
    /// The set called `name`; `custom` takes `custom` as its characters.
    pub fn from_name(name: &str, custom: &str) -> Option<Self> {
        Some(match name {
            "ascii" => Self::Ascii,
            "custom" => Self::Custom(custom.into()),
            "cp437" => Self::Cp437,
            "shades" => Self::Shades,
            "half" => Self::Half,
            "quadrants" => Self::Quadrants,
            "sextants" => Self::Sextants,
            "octants" => Self::Octants,
            "braille" => Self::Braille,
            "box" => Self::Box,
            "edges" => Self::Edges,
            "blocks" => Self::Blocks,
            "teletext" => Self::Teletext,
            "zx81" => Self::Zx81,
            "petscii" => Self::Petscii,
            "atascii" => Self::Atascii,
            "kana" => Self::Kana,
            "cjk" => Self::Cjk,
            _ => return None,
        })
    }

    /// The characters, without repeats, in a fixed order.
    pub fn chars(&self) -> Vec<char> {
        let mut out: Vec<char> = match self {
            Self::Ascii => (' '..='~').collect(),
            Self::Custom(s) => s.chars().filter(|c| !c.is_control()).collect(),
            Self::Cp437 => cp437::CP437.to_vec(),
            Self::Shades => vec![' ', '░', '▒', '▓', '█'],
            Self::Half => vec![' ', '▀', '▄', '▌', '▐', '█'],
            Self::Quadrants => mosaic::QUADRANTS.to_vec(),
            Self::Sextants => (0..64).map(mosaic::sextant).collect(),
            Self::Octants => mosaic::OCTANTS.to_vec(),
            Self::Braille => (0..=255).map(mosaic::braille).collect(),
            Self::Box => std::iter::once(' ').chain(range(0x2500, 0x257f)).collect(),
            Self::Edges => vec![' ', '-', '|', '/', '\\', '_'],
            Self::Blocks => std::iter::once(' ').chain(range(0x2580, 0x259f)).collect(),
            Self::Teletext => (0..64)
                .map(mosaic::sextant)
                .chain((1..64).map(mosaic::separated_sextant))
                .collect(),
            Self::Zx81 => ZX81.chars().collect(),
            Self::Petscii => (' '..='~').chain(PETSCII.chars()).collect(),
            Self::Atascii => (' '..='~').chain(ATASCII.chars()).collect(),
            Self::Kana => std::iter::once('\u{3000}')
                .chain(range(0x3041, 0x3096))
                .chain(range(0x30a1, 0x30fa))
                .collect(),
            Self::Cjk => std::iter::once('\u{3000}')
                .chain(range(0x3041, 0x3096))
                .chain(range(0x30a1, 0x30fa))
                .chain(range(0xff01, 0xff5e))
                .chain(range(0x4e00, 0x9fff))
                .collect(),
        };
        let mut seen = std::collections::HashSet::new();
        out.retain(|c| seen.insert(*c));
        out
    }
}

fn range(first: u32, last: u32) -> impl Iterator<Item = char> {
    (first..=last).filter_map(char::from_u32)
}

/// The ZX81 character set in ROM order (codes 0–63, then the inverse graphics of 128–138 that have
/// Unicode characters), as Unicode's Symbols for Legacy Computing maps it.
const ZX81: &str = " ▘▝▀▖▌▞▛▒\u{1fb8f}\u{1fb8e}\"£$:?()><=+-*/;,.0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ█▟▙▄▜▐▚▗\u{1fb90}\u{1fb91}\u{1fb92}";

/// PETSCII's graphics that have a geometric Unicode counterpart.
const PETSCII: &str = "─│┼╭╮╰╯├┤┬┴┌┐└┘╱╲╳▌▐▀▄▖▗▘▝▚▞▙▛▜▟█▁▂▃▅▆▇▏▎▍▋▊▉▔▕\u{1fb70}\u{1fb71}\u{1fb72}\u{1fb73}\u{1fb74}\u{1fb75}\u{1fb76}\u{1fb77}\u{1fb78}\u{1fb79}\u{1fb7a}\u{1fb7b}\u{1fb7c}\u{1fb7d}\u{1fb7e}\u{1fb7f}\u{1fb82}\u{1fb83}\u{1fb87}\u{1fb88}▒\u{1fb8c}\u{1fb8d}\u{1fb8e}\u{1fb8f}\u{1fb95}\u{1fb96}◤◥◣◢●○";

/// ATASCII's graphics that have a geometric Unicode counterpart.
const ATASCII: &str = "┤┘╱╲◢▗◣▝▘▔▁▖┼●▄▎┬┴▌└├┐┌─▐▀◤◥┃━";

/// Whether `c` takes two cells, after the East Asian Width property (UAX #11): the wide and
/// full-width ranges, approximated by their blocks.
pub fn is_wide(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x1100..=0x115f
            | 0x2e80..=0x303e
            | 0x3041..=0x33ff
            | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xa000..=0xa4cf
            | 0xac00..=0xd7a3
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe4f
            | 0xff00..=0xff60
            | 0xffe0..=0xffe6
            | 0x1f300..=0x1f64f
            | 0x1f900..=0x1f9ff
            | 0x20000..=0x2fffd
            | 0x30000..=0x3fffd
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_have_their_sizes() {
        assert_eq!(Charset::Ascii.chars().len(), 95);
        assert_eq!(Charset::Sextants.chars().len(), 64);
        assert_eq!(Charset::Octants.chars().len(), 256);
        assert_eq!(Charset::Braille.chars().len(), 256);
        assert_eq!(Charset::Quadrants.chars().len(), 16);
        assert_eq!(Charset::Teletext.chars().len(), 127);
        assert_eq!(Charset::Custom("aab c".into()).chars(), vec!['a', 'b', ' ', 'c']);
        // 0x00 and 0x20 are both a space.
        assert_eq!(Charset::Cp437.chars().len(), 255);
        for (name, _) in CHARSETS {
            assert!(Charset::from_name(name, "x").is_some(), "{name}");
        }
    }

    #[test]
    fn wide_characters() {
        assert!(is_wide('中'));
        assert!(is_wide('あ'));
        assert!(is_wide('Ａ'));
        assert!(!is_wide('A'));
        assert!(!is_wide('█'));
    }
}
