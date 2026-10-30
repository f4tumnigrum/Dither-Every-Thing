//! PC Screen Font versions 1 and 2, the Linux console font format.

use std::collections::BTreeMap;

use super::{BitmapFont, BitmapGlyph};
use crate::{Error, cp437};

fn bad(problem: &str) -> Error {
    Error::Font(format!("PSF: {problem}"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Error> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| bad("header cut short"))
}

/// Reads a PSF font. With a Unicode table, glyphs go to the characters it lists; without one,
/// glyph `i` shows code page 437 byte `i`, as the console's default mapping does.
pub(super) fn parse(bytes: &[u8]) -> Result<BitmapFont, Error> {
    let (width, height, count, glyph_bytes, data_at, table_at, utf8) = if bytes.starts_with(&[0x36, 0x04]) {
        let mode = *bytes.get(2).ok_or_else(|| bad("header cut short"))?;
        let height = u32::from(*bytes.get(3).ok_or_else(|| bad("header cut short"))?);
        let count = if mode & 1 != 0 { 512 } else { 256 };
        let table = (mode & 2 != 0).then_some(4 + count * height as usize);
        (8, height, count, height as usize, 4, table, false)
    } else if bytes.starts_with(&[0x72, 0xb5, 0x4a, 0x86]) {
        let header = u32_at(bytes, 8)? as usize;
        let flags = u32_at(bytes, 12)?;
        let count = u32_at(bytes, 16)? as usize;
        let glyph_bytes = u32_at(bytes, 20)? as usize;
        let height = u32_at(bytes, 24)?;
        let width = u32_at(bytes, 28)?;
        let table = (flags & 1 != 0).then_some(header + count * glyph_bytes);
        (width, height, count, glyph_bytes, header, table, true)
    } else {
        return Err(bad("not a PSF font"));
    };
    if width == 0 || height == 0 || width > 256 || height > 256 {
        return Err(bad("glyph size"));
    }
    let stride = (width as usize).div_ceil(8);
    if glyph_bytes < stride * height as usize || bytes.len() < data_at + count * glyph_bytes {
        return Err(bad("glyph data cut short"));
    }
    let glyph = |i: usize| -> BitmapGlyph {
        let data = &bytes[data_at + i * glyph_bytes..][..glyph_bytes];
        let mut pixels = vec![0u8; (width * height) as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                pixels[y * width as usize + x] = data[y * stride + x / 8] >> (7 - x % 8) & 1;
            }
        }
        BitmapGlyph { width, pixels }
    };
    let mut glyphs = BTreeMap::new();
    match table_at {
        Some(at) => {
            let table = bytes.get(at..).unwrap_or_default();
            let mut pos = 0;
            for i in 0..count {
                // Each glyph's entry ends with 0xFFFF (v1) or 0xFF (v2); 0xFFFE / 0xFE starts
                // sequences, which a single cell cannot show and are skipped.
                let mut in_sequence = false;
                if utf8 {
                    while pos < table.len() && table[pos] != 0xff {
                        if table[pos] == 0xfe {
                            in_sequence = true;
                            pos += 1;
                            continue;
                        }
                        let len = match table[pos] {
                            b if b < 0x80 => 1,
                            b if b >> 5 == 0b110 => 2,
                            b if b >> 4 == 0b1110 => 3,
                            _ => 4,
                        };
                        let end = (pos + len).min(table.len());
                        if let (false, Ok(s)) = (in_sequence, std::str::from_utf8(&table[pos..end]))
                            && let Some(c) = s.chars().next()
                        {
                            glyphs.entry(c).or_insert_with(|| glyph(i));
                        }
                        pos = end;
                    }
                    pos += 1;
                } else {
                    while pos + 1 < table.len() {
                        let v = u16::from_le_bytes([table[pos], table[pos + 1]]);
                        pos += 2;
                        match v {
                            0xffff => break,
                            0xfffe => in_sequence = true,
                            _ if !in_sequence => {
                                if let Some(c) = char::from_u32(u32::from(v)) {
                                    glyphs.entry(c).or_insert_with(|| glyph(i));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        None => {
            for i in 0..count.min(256) {
                glyphs.entry(cp437::decode(i as u8)).or_insert_with(|| glyph(i));
            }
        }
    }
    if glyphs.is_empty() {
        return Err(bad("no glyphs"));
    }
    Ok(BitmapFont::new("psf".into(), width, height, glyphs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_psf2_with_a_unicode_table() {
        let (count, height, width) = (2u32, 2u32, 3u32);
        let mut bytes = vec![0x72, 0xb5, 0x4a, 0x86];
        for v in [0, 32, 1, count, height, height, width] {
            bytes.extend_from_slice(&u32::to_le_bytes(v));
        }
        // Glyph 0: a top bar; glyph 1: a bottom-left dot.
        bytes.extend_from_slice(&[0b1110_0000, 0, 0, 0b1000_0000]);
        // The table: "A", end; "é", then a sequence "e + combining acute", end. The markers are
        // raw bytes 0xFF and 0xFE, which UTF-8 never uses.
        bytes.push(b'A');
        bytes.push(0xff);
        bytes.extend_from_slice("é".as_bytes());
        bytes.push(0xfe);
        bytes.extend_from_slice("e\u{301}".as_bytes());
        bytes.push(0xff);
        let font = parse(&bytes).unwrap();
        assert_eq!((font.width, font.height), (3, 2));
        assert_eq!(font.glyph('A').unwrap().pixels, vec![1, 1, 1, 0, 0, 0]);
        assert_eq!(font.glyph('é').unwrap().pixels, vec![0, 0, 0, 1, 0, 0]);
        assert!(font.glyph('e').is_none());
    }

    #[test]
    fn psf1_without_a_table_maps_through_cp437() {
        let mut bytes = vec![0x36, 0x04, 0, 1];
        bytes.extend(std::iter::repeat_n(0u8, 256));
        bytes[4 + 0xdb] = 0xff;
        let font = parse(&bytes).unwrap();
        assert_eq!(font.glyph('█').unwrap().pixels, vec![1; 8]);
    }
}
