//! SVG: rows of `<text>` with a `<tspan>` per colour run (needs the font where it is shown), or
//! glyph outlines as `<path>`s (looks the same everywhere and prints exactly).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use dither_base::{CharGrid, cell_flags};
use dither_color::Rgb8;

use super::{colors, drawn};
use crate::atlas::{AtlasOptions, metrics};
use crate::color::AnsiColors;
use crate::font::Font;
use crate::procedural;
use crate::raster::Outline;

#[derive(Debug, Clone, PartialEq)]
pub struct SvgOptions {
    /// The CSS `font-family` of `<text>`.
    pub font_family: String,
    /// What indexed cells stand for.
    pub colors: AnsiColors,
    /// Draw cell backgrounds.
    pub background: bool,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            font_family: "monospace".into(),
            colors: AnsiColors::Xterm,
            background: true,
        }
    }
}

fn hex(c: Rgb8) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn escape(c: char, out: &mut String) {
    match c {
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '&' => out.push_str("&amp;"),
        _ => out.push(c),
    }
}

/// Background rectangles, merged along rows.
fn backgrounds(grid: &CharGrid, cell: (u32, u32), table: &[u32; 256], out: &mut String) {
    let page = {
        let mut counts: BTreeMap<Rgb8, usize> = BTreeMap::new();
        for c in &grid.cells {
            *counts.entry(colors(c, table).1).or_default() += 1;
        }
        counts
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
            .map_or(Rgb8::BLACK, |(c, _)| c)
    };
    let (w, h) = (grid.cols * cell.0, grid.rows * cell.1);
    let _ = writeln!(out, "<rect width=\"{w}\" height=\"{h}\" fill=\"{}\"/>", hex(page));
    for r in 0..grid.rows {
        let row = grid.row(r);
        let mut c = 0;
        while c < row.len() {
            let bg = colors(&row[c], table).1;
            let start = c;
            while c < row.len() && colors(&row[c], table).1 == bg {
                c += 1;
            }
            if bg != page {
                let _ = writeln!(
                    out,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
                    start as u32 * cell.0,
                    r * cell.1,
                    (c - start) as u32 * cell.0,
                    cell.1,
                    hex(bg)
                );
            }
        }
    }
}

fn header(grid: &CharGrid, cell: (u32, u32)) -> String {
    let (w, h) = (grid.cols * cell.0, grid.rows * cell.1);
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n")
}

/// `<text>` per row, positioned per cell so the grid holds whatever the viewer's font advances.
pub fn write_text(grid: &CharGrid, options: &SvgOptions) -> Vec<u8> {
    let cell = grid.cell;
    let table = options.colors.table();
    let mut out = header(grid, cell);
    if options.background {
        backgrounds(grid, cell, &table, &mut out);
    }
    let size = cell.1 as f32 * 0.85;
    let _ = writeln!(
        out,
        "<g font-family=\"{}\" font-size=\"{size}\" xml:space=\"preserve\">",
        options.font_family.replace('"', "'")
    );
    for r in 0..grid.rows {
        let baseline = r as f32 * cell.1 as f32 + cell.1 as f32 * 0.8;
        let _ = write!(out, "<text y=\"{baseline}\">");
        let mut run: Option<(Rgb8, bool)> = None;
        for (c, cell_value) in drawn(grid.row(r)) {
            let ch = cell_value.char();
            if ch == ' ' || ch == '\u{3000}' {
                continue;
            }
            let fg = colors(cell_value, &table).0;
            let bold = cell_value.has(cell_flags::BOLD);
            if run.is_some() {
                out.push_str("</tspan>");
            }
            let span = if cell_value.has(cell_flags::WIDE) { 2 } else { 1 };
            let x = c as f32 * cell.0 as f32 + span as f32 * cell.0 as f32 / 2.0;
            let _ = write!(out, "<tspan x=\"{x}\" text-anchor=\"middle\" fill=\"{}\"", hex(fg));
            if bold {
                out.push_str(" font-weight=\"bold\"");
            }
            out.push('>');
            escape(ch, &mut out);
            run = Some((fg, bold));
        }
        if run.is_some() {
            out.push_str("</tspan>");
        }
        out.push_str("</text>\n");
    }
    out.push_str("</g>\n</svg>\n");
    out.into_bytes()
}

/// Every glyph as a filled `<path>`, one per colour: outlines from `font` (the built-in font when
/// `None`), blocks and lines drawn procedurally like the atlas does, at `options`' size.
pub fn write_paths(grid: &CharGrid, font: Option<&Font>, atlas: &AtlasOptions, options: &SvgOptions) -> Vec<u8> {
    let builtin;
    let font = match font {
        Some(f) => f,
        None => {
            builtin = Font::builtin();
            &builtin
        }
    };
    let m = metrics(font, atlas);
    let cell = m.cell;
    let table = options.colors.table();
    let mut out = header(grid, cell);
    if options.background {
        backgrounds(grid, cell, &table, &mut out);
    }
    let mut outlines: HashMap<(char, bool), Option<Outline>> = HashMap::new();
    let mut by_color: BTreeMap<Rgb8, String> = BTreeMap::new();
    for r in 0..grid.rows {
        for (c, cell_value) in drawn(grid.row(r)) {
            let ch = cell_value.char();
            let wide = cell_value.has(cell_flags::WIDE);
            let outline = outlines.entry((ch, wide)).or_insert_with(|| {
                let w = if wide { 2 * cell.0 } else { cell.0 };
                let shape = (atlas.procedural || !font.has(ch))
                    .then(|| procedural::shape(ch, w, cell.1))
                    .flatten();
                match shape {
                    Some(s) => Some(s.outline(w, cell.1)),
                    None => font.outline(ch, &m),
                }
            });
            let Some(outline) = outline.as_ref().filter(|o| !o.is_empty()) else {
                continue;
            };
            let fg = colors(cell_value, &table).0;
            let d = by_color.entry(fg).or_default();
            outline.svg_path((c as u32 * cell.0) as f32, (r * cell.1) as f32, d);
        }
    }
    for (color, d) in by_color {
        let _ = writeln!(out, "<path fill=\"{}\" d=\"{d}\"/>", hex(color));
    }
    out.push_str("</svg>\n");
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use dither_base::Cell;

    use super::*;

    #[test]
    fn text_and_paths() {
        let mut grid = CharGrid::new(3, 1, (8, 16), 0);
        grid.set(0, 0, Cell::new('A', 0xff0000, 0));
        grid.set(1, 0, Cell::new('█', 0x00ff00, 0x0000ff));
        grid.set(2, 0, Cell::new('<', 0xff0000, 0));
        let text = String::from_utf8(write_text(&grid, &SvgOptions::default())).unwrap();
        assert!(text.contains(">A</tspan>") && text.contains("&lt;"));
        assert!(text.contains("fill=\"#0000ff\""));
        let atlas = AtlasOptions {
            size: 16.0,
            ..AtlasOptions::default()
        };
        let paths = String::from_utf8(write_paths(&grid, None, &atlas, &SvgOptions::default())).unwrap();
        // One path per colour: red (A and <), green (the block, a single rectangle).
        assert_eq!(paths.matches("<path").count(), 2);
        assert!(
            paths.contains("fill=\"#00ff00\" d=\"M16 0L32 0L32 16L16 16Z\""),
            "{paths}"
        );
    }
}
