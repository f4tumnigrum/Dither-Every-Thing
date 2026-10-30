//! Palette file formats.

use crate::lab::lab_d50_to_linear;
use crate::{Palette, PaletteError, Rgb8};

pub fn read(bytes: &[u8], extension: Option<&str>) -> Result<Palette, PaletteError> {
    let extension = extension.map(str::to_ascii_lowercase);
    if extension.as_deref() == Some("act") {
        return act(bytes);
    }
    if extension.as_deref() == Some("aco") {
        return aco(bytes).map(|(palette, _)| palette);
    }
    if bytes.starts_with(b"ASEF") || extension.as_deref() == Some("ase") {
        return ase(bytes);
    }
    // No text palette starts with a zero byte, but an `.aco` file does, and may still be valid
    // UTF-8. Taken as one only when it parses to the last byte.
    if bytes.first() == Some(&0)
        && let Ok((palette, true)) = aco(bytes)
    {
        return Ok(palette);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return if matches!(bytes.len(), 768 | 772) {
            act(bytes)
        } else {
            Err(PaletteError::UnknownFormat)
        };
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = text.trim_start();
    if head.starts_with("GIMP Palette") {
        return gpl(text);
    }
    if head.starts_with("JASC-PAL") {
        return jasc(text);
    }
    match extension.as_deref() {
        Some("gpl") => gpl(text),
        Some("pal") => jasc(text),
        Some("txt") => paint_net(text),
        _ => hex(text),
    }
}

fn problem(line: usize, text: &str) -> PaletteError {
    PaletteError::Line {
        line: line + 1,
        problem: format!("cannot read {:?}", text.trim()),
    }
}

/// One `rrggbb` per line (Lospec's `.hex`).
fn hex(text: &str) -> Result<Palette, PaletteError> {
    let mut colors = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with("//") {
            continue;
        }
        colors.push(Rgb8::parse(line).ok_or_else(|| problem(i, line))?);
    }
    Palette::new(colors)
}

fn rgb_triple(i: usize, line: &str) -> Result<Rgb8, PaletteError> {
    let mut parts = line.split_whitespace().map(str::parse::<u8>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(r)), Some(Ok(g)), Some(Ok(b))) => Ok(Rgb8::new(r, g, b)),
        _ => Err(problem(i, line)),
    }
}

/// GIMP: a header, optional `Name:` and `Columns:` lines, `#` comments, then `R G B name`.
fn gpl(text: &str) -> Result<Palette, PaletteError> {
    let mut colors = Vec::new();
    for (i, line) in text.lines().enumerate().skip(1) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("Name:") || line.starts_with("Columns:") {
            continue;
        }
        colors.push(rgb_triple(i, line)?);
    }
    Palette::new(colors)
}

/// JASC (Paint Shop Pro): `JASC-PAL`, `0100`, a count, then `R G B` lines.
fn jasc(text: &str) -> Result<Palette, PaletteError> {
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, line)| (i, line.trim()))
        .filter(|(_, l)| !l.is_empty());
    lines.next();
    match lines.next() {
        Some((_, "0100")) => {}
        Some((i, line)) => return Err(problem(i, line)),
        None => return Err(PaletteError::Empty),
    }
    let count = match lines.next() {
        Some((i, line)) => line.parse::<usize>().map_err(|_| problem(i, line))?,
        None => return Err(PaletteError::Empty),
    };
    let colors = lines
        .take(count)
        .map(|(i, line)| rgb_triple(i, line))
        .collect::<Result<Vec<_>, _>>()?;
    if colors.len() != count {
        return Err(PaletteError::Line {
            line: count + 3,
            problem: format!("expected {count} colors"),
        });
    }
    Palette::new(colors)
}

/// Paint.NET: `;` comments, then `AARRGGBB` (or `RRGGBB`) per line.
fn paint_net(text: &str) -> Result<Palette, PaletteError> {
    let mut colors = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let rgb = if line.len() == 8 { &line[2..] } else { line };
        colors.push(Rgb8::parse(rgb).ok_or_else(|| problem(i, line))?);
    }
    Palette::new(colors)
}

/// Adobe Color Table: 256 RGB triples, then optionally a big-endian count and transparent index.
fn act(bytes: &[u8]) -> Result<Palette, PaletteError> {
    let table = bytes.get(..768).ok_or(PaletteError::UnknownFormat)?;
    let count = match bytes.get(768..770) {
        Some(&[hi, lo]) => usize::from(u16::from_be_bytes([hi, lo])).clamp(1, 256),
        _ => 256,
    };
    let colors = table
        .as_chunks::<3>()
        .0
        .iter()
        .take(count)
        .map(|&[r, g, b]| Rgb8::new(r, g, b))
        .collect();
    Palette::new(colors)
}

/// Big-endian reads that fail past the end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], PaletteError> {
        let slice = self.bytes.get(self.at..self.at + n).ok_or_else(|| truncated(self.at))?;
        self.at += n;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, PaletteError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, PaletteError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, PaletteError> {
        Ok(f32::from_bits(self.u32()?))
    }
}

fn truncated(at: usize) -> PaletteError {
    PaletteError::Line {
        line: 0,
        problem: format!("the file ends early, at byte {at}"),
    }
}

fn unsupported(what: String) -> PaletteError {
    PaletteError::Line { line: 0, problem: what }
}

/// sRGB from 0–1 ink amounts, without a print profile: each ink takes away its share of one primary.
fn from_cmyk(c: f32, m: f32, y: f32, k: f32) -> Rgb8 {
    let channel = |ink: f32| ((1.0 - ink.clamp(0.0, 1.0)) * (1.0 - k.clamp(0.0, 1.0)) * 255.0).round() as u8;
    Rgb8::new(channel(c), channel(m), channel(y))
}

fn from_unit(r: f32, g: f32, b: f32) -> Rgb8 {
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb8::new(channel(r), channel(g), channel(b))
}

/// From hue (degrees), saturation and brightness in 0–1.
fn from_hsb(hue: f32, saturation: f32, brightness: f32) -> Rgb8 {
    let h = (hue.rem_euclid(360.0)) / 60.0;
    let chroma = brightness * saturation;
    let x = chroma * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = brightness - chroma;
    from_unit(r + m, g + m, b + m)
}

/// Adobe Swatch Exchange (`.ase`): `ASEF`, a version, a block count, then blocks. Color blocks
/// hold a UTF-16 name, a model (`RGB `, `CMYK`, `LAB `, `Gray`) with big-endian `f32` values and a
/// type; group blocks only frame them. RGB and gray are 0–1 sRGB values, CMYK 0–1 ink amounts, and
/// Lab has `L` in 0–1 with `a` and `b` as they are, relative to D50.
fn ase(bytes: &[u8]) -> Result<Palette, PaletteError> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"ASEF" {
        return Err(PaletteError::UnknownFormat);
    }
    r.take(4)?;
    let blocks = r.u32()?;
    let mut colors = Vec::new();
    for _ in 0..blocks {
        let kind = r.u16()?;
        let length = r.u32()? as usize;
        let body = r.take(length)?;
        if kind != 0x0001 {
            continue;
        }
        let mut b = Reader::new(body);
        let name_units = usize::from(b.u16()?);
        b.take(name_units * 2)?;
        let model = b.take(4)?;
        let color = match model {
            b"RGB " => from_unit(b.f32()?, b.f32()?, b.f32()?),
            b"CMYK" => from_cmyk(b.f32()?, b.f32()?, b.f32()?, b.f32()?),
            b"LAB " => Rgb8::from_linear(lab_d50_to_linear([b.f32()? * 100.0, b.f32()?, b.f32()?])),
            b"Gray" => {
                let v = b.f32()?;
                from_unit(v, v, v)
            }
            other => {
                return Err(unsupported(format!("color model {:?}", String::from_utf8_lossy(other))));
            }
        };
        colors.push(color);
    }
    Palette::new(colors)
}

/// One section of a Photoshop `.aco` file: the colors, and where the section ends.
fn aco_section(r: &mut Reader<'_>, version: u16) -> Result<Vec<Rgb8>, PaletteError> {
    let count = r.u16()?;
    let mut colors = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let space = r.u16()?;
        let [w, x, y, z] = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
        if version == 2 {
            // A name: a length in UTF-16 units (with the terminator), then the units.
            let units = r.u32()? as usize;
            r.take(units * 2)?;
        }
        let unit = |v: u16| f32::from(v) / 65535.0;
        let color = match space {
            0 => Rgb8::new((w >> 8) as u8, (x >> 8) as u8, (y >> 8) as u8),
            1 => from_hsb(unit(w) * 360.0, unit(x), unit(y)),
            2 => from_cmyk(1.0 - unit(w), 1.0 - unit(x), 1.0 - unit(y), 1.0 - unit(z)),
            7 => Rgb8::from_linear(lab_d50_to_linear([
                f32::from(w) / 100.0,
                f32::from(x.cast_signed()) / 100.0,
                f32::from(y.cast_signed()) / 100.0,
            ])),
            8 => {
                let v = 1.0 - f32::from(w.min(10_000)) / 10_000.0;
                from_unit(v, v, v)
            }
            other => {
                return Err(unsupported(format!(
                    "color space {other} (spot-color books are not read)"
                )));
            }
        };
        colors.push(color);
    }
    Ok(colors)
}

/// Photoshop color swatches (`.aco`): a version 1 section (`1`, a count, then for each color a
/// space id and four big-endian `u16`), optionally followed by a version 2 section that repeats the
/// colors with names; a file may also hold the version 2 section alone. Spaces: 0 RGB (0–65535),
/// 1 HSB (hue 0–65535 for 0–360°), 2 CMYK (65535 for no ink), 7 Lab (`L` 0–10000, `a` and `b`
/// signed hundredths, D50), 8 grayscale (0–10000 of black ink). Also says whether the sections
/// reached the last byte.
fn aco(bytes: &[u8]) -> Result<(Palette, bool), PaletteError> {
    let mut r = Reader::new(bytes);
    let version = r.u16()?;
    if version != 1 && version != 2 {
        return Err(PaletteError::UnknownFormat);
    }
    let colors = aco_section(&mut r, version)?;
    if version == 1 && r.at < bytes.len() {
        // The named copy; its colors are the same.
        if r.u16()? != 2 {
            return Err(unsupported("a second section that is not version 2".into()));
        }
        aco_section(&mut r, 2)?;
    }
    Ok((Palette::new(colors)?, r.at == bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(palette: &Palette) -> Vec<String> {
        palette.colors().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn reads_gimp() {
        let text = "GIMP Palette\nName: Test\nColumns: 2\n# comment\n  0   0   0\tBlack\n255 128 1 Orange\n";
        assert_eq!(
            rgb(&read(text.as_bytes(), Some("gpl")).unwrap()),
            ["#000000", "#ff8001"]
        );
    }

    #[test]
    fn reads_jasc() {
        let text = "JASC-PAL\r\n0100\r\n2\r\n0 0 0\r\n255 255 255\r\n";
        assert_eq!(rgb(&read(text.as_bytes(), None).unwrap()), ["#000000", "#ffffff"]);
        assert!(read(b"JASC-PAL\n0100\n3\n0 0 0\n", None).is_err());
    }

    #[test]
    fn reads_hex_and_paint_net() {
        assert_eq!(
            rgb(&read(b"0f380f\n9bbc0f\n", Some("hex")).unwrap()),
            ["#0f380f", "#9bbc0f"]
        );
        let text = "; paint.net\nFF0F380F\nff9bbc0f\n";
        assert_eq!(
            rgb(&read(text.as_bytes(), Some("txt")).unwrap()),
            ["#0f380f", "#9bbc0f"]
        );
        assert!(matches!(
            read(b"zz\n", Some("hex")),
            Err(PaletteError::Line { line: 1, .. })
        ));
    }

    /// An `.ase` color block.
    fn ase_color(name: &str, model: &[u8; 4], values: &[f32]) -> Vec<u8> {
        let mut body = Vec::new();
        let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
        body.extend((units.len() as u16).to_be_bytes());
        body.extend(units.iter().flat_map(|u| u.to_be_bytes()));
        body.extend(model);
        body.extend(values.iter().flat_map(|v| v.to_be_bytes()));
        body.extend(2u16.to_be_bytes());
        let mut block = 1u16.to_be_bytes().to_vec();
        block.extend((body.len() as u32).to_be_bytes());
        block.extend(body);
        block
    }

    #[test]
    fn reads_ase() {
        let mut bytes = b"ASEF".to_vec();
        bytes.extend([0, 1, 0, 0]);
        bytes.extend(6u32.to_be_bytes());
        // A group start with a name, then colors in each model, then the group end.
        let mut group = 0xc001u16.to_be_bytes().to_vec();
        group.extend(8u32.to_be_bytes());
        group.extend([0, 2, 0, b'g', 0, 0, 0, 0]);
        bytes.extend(group);
        bytes.extend(ase_color("Red", b"RGB ", &[1.0, 0.0, 0.0]));
        bytes.extend(ase_color("Cyan", b"CMYK", &[1.0, 0.0, 0.0, 0.0]));
        bytes.extend(ase_color("Gray", b"Gray", &[0.5]));
        bytes.extend(ase_color("White", b"LAB ", &[1.0, 0.0, 0.0]));
        bytes.extend(0xc002u16.to_be_bytes());
        bytes.extend(0u32.to_be_bytes());
        assert_eq!(
            rgb(&read(&bytes, None).unwrap()),
            ["#ff0000", "#00ffff", "#808080", "#ffffff"]
        );
        assert!(read(&bytes[..bytes.len() - 20], Some("ase")).is_err());
    }

    #[test]
    fn reads_aco_versions_one_and_two() {
        let colors: [(u16, [u16; 4]); 5] = [
            (0, [0xffff, 0x8000, 0, 0]),
            (1, [0, 0xffff, 0xffff, 0]),
            (2, [0, 0xffff, 0xffff, 0xffff]),
            (7, [10_000, 0, 0, 0]),
            (8, [10_000, 0, 0, 0]),
        ];
        let mut v1 = vec![0, 1];
        v1.extend((colors.len() as u16).to_be_bytes());
        for (space, values) in colors {
            v1.extend(space.to_be_bytes());
            v1.extend(values.iter().flat_map(|v| v.to_be_bytes()));
        }
        let expected = ["#ff8000", "#ff0000", "#00ffff", "#ffffff", "#000000"];
        assert_eq!(rgb(&read(&v1, None).unwrap()), expected);
        // Version 2 alone, with names.
        let mut v2 = vec![0, 2];
        v2.extend(1u16.to_be_bytes());
        v2.extend(0u16.to_be_bytes());
        v2.extend([0x1234u16, 0x5678, 0x9abc, 0].iter().flat_map(|v| v.to_be_bytes()));
        v2.extend(2u32.to_be_bytes());
        v2.extend([0, b'x', 0, 0]);
        assert_eq!(rgb(&read(&v2, Some("aco")).unwrap()), ["#12569a"]);
        // Version 1 followed by version 2, as Photoshop writes: the first section is read.
        let mut both = v1.clone();
        both.extend(&v2);
        assert_eq!(rgb(&read(&both, None).unwrap()).len(), 5);
        assert!(read(&v1[..v1.len() - 1], Some("aco")).is_err());
    }

    #[test]
    fn reads_act_with_count() {
        let mut bytes = vec![0u8; 772];
        bytes[3..6].copy_from_slice(&[255, 0, 0]);
        bytes[768..770].copy_from_slice(&2u16.to_be_bytes());
        bytes[770..772].copy_from_slice(&0xffffu16.to_be_bytes());
        assert_eq!(rgb(&read(&bytes, Some("act")).unwrap()), ["#000000", "#ff0000"]);
        assert_eq!(read(&bytes[..768], Some("act")).unwrap().len(), 256);
    }
}
