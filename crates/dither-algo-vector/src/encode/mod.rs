//! Encoders from point and path sets to plotter, laser, CNC and print files. Each takes an options
//! struct with a [`Placement`](crate::Placement) that puts composition pixels on paper in mm, and
//! returns the file's bytes; reading and writing files is the host's business.

mod dxf;
mod gcode;
mod hpgl;
mod pdf;
mod svg;

pub use dxf::{DxfOptions, dxf};
pub use gcode::{GcodeOptions, GcodeUnits, RasterGcodeOptions, Tool, gcode, gcode_raster};
pub use hpgl::{HpglOptions, hpgl};
pub use pdf::{PdfColor, PdfOptions, pdf, pdf_points};
pub use svg::{SvgOptions, svg, svg_points};

use dither_base::{Path, PathSet, PenLayer};

/// A number with at most `precision` decimals, without trailing zeros or a negative zero.
pub(crate) fn num(v: f64, precision: usize) -> String {
    let mut s = format!("{v:.precision$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// The pen for layer `index`: the set's own, or black and named by number.
pub(crate) fn pen(layers: &[PenLayer], index: u16) -> PenLayer {
    layers.get(usize::from(index)).cloned().unwrap_or_else(|| PenLayer {
        name: format!("Pen {}", u32::from(index) + 1),
        color: 0,
        width: 1.0,
    })
}

/// The paths grouped by layer, layers in index order, paths in their order within each.
pub(crate) fn by_layer(set: &PathSet) -> Vec<(u16, Vec<&Path>)> {
    let mut layers: Vec<u16> = set.paths.iter().map(|p| p.layer).collect();
    layers.sort_unstable();
    layers.dedup();
    layers
        .into_iter()
        .map(|l| {
            (
                l,
                set.paths
                    .iter()
                    .filter(|p| p.layer == l && !p.points.is_empty())
                    .collect(),
            )
        })
        .collect()
}

/// The stroke width of a path in composition pixels: its own, else its pen's.
pub(crate) fn stroke_width(path: &Path, pen: &PenLayer) -> f32 {
    if path.width > 0.0 {
        path.width
    } else if pen.width > 0.0 {
        pen.width
    } else {
        1.0
    }
}

/// The points a pen visits for a path, closing loops by returning to the start.
pub(crate) fn stroke_points(path: &Path) -> impl Iterator<Item = [f32; 2]> + '_ {
    let back = (path.closed && path.points.len() > 2).then(|| path.points[0]);
    path.points.iter().copied().chain(back)
}

/// `0xRRGGBB` as sRGB components in `0..=1`.
pub(crate) fn rgb_unit(color: u32) -> [f32; 3] {
    [(color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff].map(|c| c as f32 / 255.0)
}

/// A naive CMYK for an sRGB color, with full gray component replacement: `k = 1 − max(r, g, b)`.
/// Good enough for spot-color stand-ins and proofs; real separations come from an ICC profile.
pub fn cmyk_of(color: u32) -> [f32; 4] {
    let [r, g, b] = rgb_unit(color);
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let c = |v: f32| ((1.0 - v - k) / (1.0 - k)).clamp(0.0, 1.0);
    [c(r), c(g), c(b), k]
}

#[cfg(test)]
pub(crate) mod check {
    //! Small structural checks of encoded output, shared by the encoder tests.

    /// Checks that `text` is well-formed XML as far as the SVG writer can make it: balanced tags,
    /// quoted attributes, one root. Returns the element names in document order.
    pub(crate) fn xml(text: &str) -> Result<Vec<String>, String> {
        let mut stack: Vec<String> = Vec::new();
        let mut names = Vec::new();
        let mut rest = text;
        let mut roots = 0;
        while let Some(open) = rest.find('<') {
            if !rest[..open].trim().is_empty() && stack.is_empty() {
                return Err(format!("text outside the root: {:?}", &rest[..open]));
            }
            rest = &rest[open..];
            let close = rest.find('>').ok_or("unclosed tag")?;
            let tag = &rest[1..close];
            rest = &rest[close + 1..];
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                let top = stack.pop().ok_or("close without open")?;
                if top != name.trim() {
                    return Err(format!("</{name}> closes <{top}>"));
                }
                continue;
            }
            let self_closing = tag.ends_with('/');
            let body = tag.trim_end_matches('/');
            let name = body.split_whitespace().next().ok_or("empty tag")?.to_string();
            attributes(&body[name.len()..])?;
            if stack.is_empty() {
                roots += 1;
            }
            names.push(name.clone());
            if !self_closing {
                stack.push(name);
            }
        }
        if !stack.is_empty() {
            return Err(format!("unclosed {stack:?}"));
        }
        if roots != 1 {
            return Err(format!("{roots} roots"));
        }
        Ok(names)
    }

    fn attributes(mut s: &str) -> Result<(), String> {
        loop {
            s = s.trim_start();
            if s.is_empty() {
                return Ok(());
            }
            let eq = s.find('=').ok_or_else(|| format!("attribute without value: {s:?}"))?;
            let name = &s[..eq];
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || ":-_".contains(c)) {
                return Err(format!("bad attribute name {name:?}"));
            }
            s = &s[eq + 1..];
            let quote = s.chars().next().ok_or("missing value")?;
            if quote != '"' {
                return Err(format!("unquoted value for {name}"));
            }
            let end = s[1..].find('"').ok_or("unterminated value")?;
            if s[1..1 + end].contains('<') {
                return Err("< in a value".into());
            }
            s = &s[end + 2..];
        }
    }

    /// Checks a PDF's header, trailer and cross-reference table: `startxref` points at `xref`,
    /// and every in-use entry points at `n 0 obj`. Works on bytes, since the header's binary
    /// marker is not text.
    pub(crate) fn pdf(bytes: &[u8]) -> Result<usize, String> {
        let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
        let rfind = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).rposition(|w| w == needle);
        let text_at =
            |at: usize, len: usize| String::from_utf8_lossy(&bytes[at..(at + len).min(bytes.len())]).into_owned();
        if !bytes.starts_with(b"%PDF-1.") {
            return Err("no %PDF header".into());
        }
        if !text_at(bytes.len().saturating_sub(8), 8).trim_end().ends_with("%%EOF") {
            return Err("no %%EOF".into());
        }
        let at = rfind(bytes, b"startxref").ok_or("no startxref")?;
        let offset: usize = text_at(at + 9, 32)
            .split_whitespace()
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or("bad startxref")?;
        if !bytes[offset..].starts_with(b"xref") {
            return Err(format!("startxref {offset} does not point at xref"));
        }
        let table = String::from_utf8_lossy(&bytes[offset..]).into_owned();
        let mut lines = table.lines().skip(1);
        let header = lines.next().ok_or("no xref section")?;
        let mut parts = header.split_whitespace();
        let first: usize = parts.next().and_then(|s| s.parse().ok()).ok_or("bad xref start")?;
        let count: usize = parts.next().and_then(|s| s.parse().ok()).ok_or("bad xref count")?;
        let mut objects = 0;
        for n in first..first + count {
            let entry = lines.next().ok_or("short xref")?;
            let fields: Vec<&str> = entry.split_whitespace().collect();
            if fields.len() != 3 {
                return Err(format!("bad xref entry {entry:?}"));
            }
            if fields[2] == "n" {
                let at: usize = fields[0].parse().map_err(|_| "bad offset")?;
                if !bytes[at..].starts_with(format!("{n} 0 obj").as_bytes()) {
                    return Err(format!("object {n} is not at {at}"));
                }
                objects += 1;
            }
        }
        if find(&bytes[offset..], b"trailer").is_none() {
            return Err("no trailer".into());
        }
        Ok(objects)
    }

    /// Checks that every line of G-code is blank, a comment, or words of a letter and a number
    /// (with an optional trailing comment), and returns the lines with words.
    pub(crate) fn gcode(text: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let code = line.split(';').next().unwrap_or("").trim();
            let code = match (code.find('('), code.find(')')) {
                (Some(a), Some(b)) if b > a => format!("{}{}", &code[..a], &code[b + 1..]),
                (None, None) => code.to_string(),
                _ => return Err(format!("line {}: unbalanced comment", n + 1)),
            };
            let code = code.trim();
            if code.is_empty() {
                continue;
            }
            for word in code.split_whitespace() {
                let mut chars = word.chars();
                let letter = chars.next().ok_or("empty word")?;
                let value: String = chars.collect();
                if !letter.is_ascii_uppercase() || value.is_empty() || value.parse::<f64>().is_err() {
                    return Err(format!("line {}: bad word {word:?} in {line:?}", n + 1));
                }
                if value.contains('e') || value.contains('E') || value.contains("inf") || value.contains("NaN") {
                    return Err(format!("line {}: {word:?} is not a plain number", n + 1));
                }
            }
            out.push(code.to_string());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(1.5, 3), "1.5");
        assert_eq!(num(2.0, 3), "2");
        assert_eq!(num(-0.0001, 3), "0");
        assert_eq!(num(-12.34567, 2), "-12.35");
        assert_eq!(num(100.0, 0), "100");
    }

    #[test]
    fn cmyk_of_primaries() {
        assert_eq!(cmyk_of(0x000000), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(cmyk_of(0xffffff), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(cmyk_of(0x00ffff), [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_checks_catch_bad_output() {
        assert!(check::xml("<a><b/></a>").is_ok());
        assert!(check::xml("<a><b></a>").is_err());
        assert!(check::xml("<a x=1/>").is_err());
        assert!(check::gcode("G1 X1.5 Y-2 ; move\n(comment)\nM3 S1000").is_ok());
        assert!(check::gcode("G1 X1.5Y2").is_err());
        assert!(check::gcode("G1 X1e5").is_err());
    }
}
