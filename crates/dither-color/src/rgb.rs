use std::fmt;

use crate::transfer::{decode_u8, encode_u8};

/// An 8-bit sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb8 {
    pub const BLACK: Rgb8 = Rgb8::new(0, 0, 0);
    pub const WHITE: Rgb8 = Rgb8::new(255, 255, 255);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// From `0xRRGGBB`.
    pub const fn from_u32(rgb: u32) -> Self {
        Self::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    /// From `#rgb`, `#rrggbb`, `rgb` or `rrggbb`.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.trim();
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        match hex.len() {
            3 => {
                let spread = |nibble: u32| ((nibble & 0xf) * 0x11) as u8;
                Some(Self::new(spread(value >> 8), spread(value >> 4), spread(value)))
            }
            6 => Some(Self::from_u32(value)),
            _ => None,
        }
    }

    pub fn linear(self) -> [f32; 3] {
        [decode_u8(self.r), decode_u8(self.g), decode_u8(self.b)]
    }

    pub fn from_linear([r, g, b]: [f32; 3]) -> Self {
        Self::new(encode_u8(r), encode_u8(g), encode_u8(b))
    }

    pub const fn is_gray(self) -> bool {
        self.r == self.g && self.g == self.b
    }
}

impl fmt::Display for Rgb8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_forms() {
        assert_eq!(Rgb8::parse("#0f380f"), Some(Rgb8::new(0x0f, 0x38, 0x0f)));
        assert_eq!(Rgb8::parse("FFF"), Some(Rgb8::WHITE));
        assert_eq!(Rgb8::parse("#12345"), None);
        assert_eq!(Rgb8::parse("+12345"), None);
        assert_eq!(Rgb8::new(1, 2, 255).to_string(), "#0102ff");
    }
}
