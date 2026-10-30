//! Glyph Bitmap Distribution Format 2.1 (Adobe, 1993), the X11 bitmap font format.

use std::collections::BTreeMap;

use super::{BitmapFont, BitmapGlyph};
use crate::Error;

fn bad(problem: impl Into<String>) -> Error {
    Error::Font(format!("BDF: {}", problem.into()))
}

fn numbers(rest: &str) -> Vec<i32> {
    rest.split_whitespace().filter_map(|v| v.parse().ok()).collect()
}

/// A glyph as the file gives it: encoding, advance, bounding box and bitmap rows.
type RawGlyph = (i64, i32, [i32; 4], Vec<Vec<u8>>);

/// Reads a BDF font into cells of the font's bounding box, each glyph placed on the shared
/// baseline at its own offset.
pub(super) fn parse(bytes: &[u8]) -> Result<BitmapFont, Error> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines();
    let mut name = String::from("bdf");
    let mut bbox = [0i32; 4];
    let (mut ascent, mut descent) = (None, None);
    let mut glyphs = BTreeMap::new();
    let mut raw: Vec<RawGlyph> = Vec::new();
    while let Some(line) = lines.next() {
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "FONT" => name = rest.trim().into(),
            "FONTBOUNDINGBOX" => {
                let v = numbers(rest);
                if v.len() != 4 {
                    return Err(bad("FONTBOUNDINGBOX needs four numbers"));
                }
                bbox = [v[0], v[1], v[2], v[3]];
            }
            "FONT_ASCENT" => ascent = numbers(rest).first().copied(),
            "FONT_DESCENT" => descent = numbers(rest).first().copied(),
            "STARTCHAR" => {
                let mut encoding = -1i64;
                let mut advance = bbox[0];
                let mut glyph_box = bbox;
                let mut rows = Vec::new();
                for line in lines.by_ref() {
                    let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
                    match key {
                        "ENCODING" => encoding = numbers(rest).first().map_or(-1, |&v| i64::from(v)),
                        "DWIDTH" => advance = numbers(rest).first().copied().unwrap_or(advance),
                        "BBX" => {
                            let v = numbers(rest);
                            if v.len() == 4 {
                                glyph_box = [v[0], v[1], v[2], v[3]];
                            }
                        }
                        "BITMAP" => {
                            for row in lines.by_ref() {
                                let row = row.trim();
                                if row == "ENDCHAR" {
                                    break;
                                }
                                let bytes: Vec<u8> = (0..row.len() / 2)
                                    .filter_map(|i| u8::from_str_radix(&row[i * 2..i * 2 + 2], 16).ok())
                                    .collect();
                                rows.push(bytes);
                            }
                            break;
                        }
                        "ENDCHAR" => break,
                        _ => {}
                    }
                }
                raw.push((encoding, advance, glyph_box, rows));
            }
            _ => {}
        }
    }
    if bbox[0] <= 0 || bbox[1] <= 0 {
        return Err(bad("no FONTBOUNDINGBOX"));
    }
    let ascent = ascent.unwrap_or(bbox[1] + bbox[3]);
    let descent = descent.unwrap_or(-bbox[3]);
    let height = u32::try_from(ascent + descent)
        .ok()
        .filter(|&h| h > 0)
        .ok_or_else(|| bad("no height"))?;
    let width = u32::try_from(bbox[0]).map_err(|_| bad("width"))?;
    for (encoding, advance, [bw, bh, bx, by], rows) in raw {
        let Some(c) = u32::try_from(encoding).ok().and_then(char::from_u32) else {
            continue;
        };
        let glyph_width = u32::try_from(advance.max(bw + bx.max(0)).max(1)).unwrap_or(width);
        let mut pixels = vec![0u8; (glyph_width * height) as usize];
        // Rows run from the top of the glyph box, whose bottom is `by` above the baseline.
        let top = ascent - (by + bh);
        for (r, row) in rows.iter().enumerate().take(bh.max(0) as usize) {
            let y = top + r as i32;
            if y < 0 || y >= height as i32 {
                continue;
            }
            for x in 0..bw.max(0) {
                let byte = row.get((x / 8) as usize).copied().unwrap_or(0);
                if byte >> (7 - x % 8) & 1 == 1 {
                    let tx = bx + x;
                    if tx >= 0 && (tx as u32) < glyph_width {
                        pixels[(y as u32 * glyph_width + tx as u32) as usize] = 1;
                    }
                }
            }
        }
        glyphs.insert(
            c,
            BitmapGlyph {
                width: glyph_width,
                pixels,
            },
        );
    }
    if glyphs.is_empty() {
        return Err(bad("no glyphs"));
    }
    Ok(BitmapFont::new(name, width, height, glyphs))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: &str = "STARTFONT 2.1
FONT -test-tiny
SIZE 4 75 75
FONTBOUNDINGBOX 4 5 0 -1
FONT_ASCENT 4
FONT_DESCENT 1
CHARS 1
STARTCHAR A
ENCODING 65
SWIDTH 500 0
DWIDTH 4 0
BBX 3 4 0 0
BITMAP
40
A0
E0
A0
ENDCHAR
ENDFONT
";

    #[test]
    fn reads_a_glyph_onto_the_baseline() {
        let font = parse(FONT.as_bytes()).unwrap();
        assert_eq!((font.width, font.height), (4, 5));
        let a = font.glyph('A').unwrap();
        let rows: Vec<&[u8]> = a.pixels.chunks(4).collect();
        assert_eq!(rows[0], &[0, 1, 0, 0]);
        assert_eq!(rows[2], &[1, 1, 1, 0]);
        assert_eq!(rows[4], &[0, 0, 0, 0]);
    }
}
