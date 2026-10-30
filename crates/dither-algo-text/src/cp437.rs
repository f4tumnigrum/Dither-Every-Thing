//! Code page 437, the IBM PC character set that ANSI art is drawn in.
//!
//! Bytes 0x80–0xFF follow Unicode's mapping table `MAPPINGS/VENDORS/MICSFT/PC/CP437.TXT`
//! (© Unicode, Inc., Unicode License v3). That table maps 0x00–0x1F and 0x7F to control codes; ANSI
//! art shows the IBM glyphs there instead (☺, ♥, ►, ⌂, …), so those follow the IBM PC character
//! ROM as transcribed in the Unicode chart notes. 0x00 shows as a space.

use std::collections::HashMap;
use std::sync::LazyLock;

pub const CP437: [char; 256] = [
    ' ', '☺', '☻', '♥', '♦', '♣', '♠', '•', '◘', '○', '◙', '♂', '♀', '♪', '♫', '☼', //
    '►', '◄', '↕', '‼', '¶', '§', '▬', '↨', '↑', '↓', '→', '←', '∟', '↔', '▲', '▼', //
    ' ', '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/', //
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?', //
    '@', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', //
    'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '[', '\\', ']', '^', '_', //
    '`', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', //
    'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', '{', '|', '}', '~', '⌂', //
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', //
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', //
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', //
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', //
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', //
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', //
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', //
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

static ENCODE: LazyLock<HashMap<char, u8>> = LazyLock::new(|| {
    let mut map = HashMap::with_capacity(256);
    for (byte, &c) in CP437.iter().enumerate() {
        map.entry(c).or_insert(byte as u8);
    }
    // 0x00 and 0x20 both show a space; files use 0x20.
    map.insert(' ', 0x20);
    // Common look-alikes outside the table.
    for (c, byte) in [
        ('β', 0xe1),
        ('Ø', 0xed),
        ('∅', 0xed),
        ('€', 0xee),
        ('Π', 0xe3),
        ('∑', 0xe4),
    ] {
        map.entry(c).or_insert(byte);
    }
    map
});

pub fn decode(byte: u8) -> char {
    CP437[usize::from(byte)]
}

/// The byte that shows `c`, if code page 437 has it.
pub fn encode(c: char) -> Option<u8> {
    ENCODE.get(&c).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_bytes_round_trip() {
        for byte in 1..=255u8 {
            if byte == 0x20 {
                continue;
            }
            assert_eq!(encode(decode(byte)), Some(byte), "{byte:#x}");
        }
        assert_eq!(encode(' '), Some(0x20));
        assert_eq!(decode(0xdb), '█');
        assert_eq!(decode(0xb0), '░');
        assert_eq!(encode('é'), Some(0x82));
    }
}
