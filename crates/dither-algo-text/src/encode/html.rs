//! HTML: a `<pre>` of `<span>`s, one per run of cells with the same colours, styled inline or by
//! classes; and the reverse, for documents this writes.

use std::collections::BTreeMap;
use std::fmt::Write;

use dither_base::{Cell, CharGrid, cell_flags};
use dither_color::Rgb8;

use super::{colors, drawn, put};
use crate::Error;
use crate::color::{AnsiColors, rgb_u32};

#[derive(Debug, Clone, PartialEq)]
pub struct HtmlOptions {
    /// A `<style>` with a class per colour, rather than a style attribute per span.
    pub classes: bool,
    /// Wrap in a full document.
    pub document: bool,
    /// The CSS `font-family`.
    pub font: String,
    /// What indexed cells stand for.
    pub colors: AnsiColors,
    /// Write backgrounds.
    pub background: bool,
}

impl Default for HtmlOptions {
    fn default() -> Self {
        Self {
            classes: false,
            document: false,
            font: "monospace".into(),
            colors: AnsiColors::Xterm,
            background: true,
        }
    }
}

fn escape(c: char, out: &mut String) {
    match c {
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '&' => out.push_str("&amp;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(c),
    }
}

fn hex(c: Rgb8) -> String {
    format!("{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// The most common background, which the `<pre>` takes so spans need not repeat it.
fn usual_background(grid: &CharGrid, table: &[u32; 256]) -> Rgb8 {
    let mut counts: BTreeMap<Rgb8, usize> = BTreeMap::new();
    for cell in &grid.cells {
        *counts.entry(colors(cell, table).1).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(Rgb8::BLACK, |(c, _)| c)
}

pub fn write(grid: &CharGrid, options: &HtmlOptions) -> Vec<u8> {
    let table = options.colors.table();
    let page = if options.background {
        usual_background(grid, &table)
    } else {
        Rgb8::BLACK
    };
    let mut body = String::with_capacity(grid.cells.len() * 8);
    let mut classes: BTreeMap<(bool, Rgb8), usize> = BTreeMap::new();
    let class = |background: bool, c: Rgb8, classes: &mut BTreeMap<(bool, Rgb8), usize>| {
        let n = classes.len();
        let id = *classes.entry((background, c)).or_insert(n);
        format!("{}{id}", if background { "b" } else { "f" })
    };
    for r in 0..grid.rows {
        let mut open: Option<(Rgb8, Option<Rgb8>, bool)> = None;
        for (_, cell) in drawn(grid.row(r)) {
            let (fg, bg) = colors(cell, &table);
            let bg = (options.background && bg != page).then_some(bg);
            let style = (fg, bg, cell.has(cell_flags::BOLD));
            if open != Some(style) {
                if open.is_some() {
                    body.push_str("</span>");
                }
                if options.classes {
                    let mut names = vec![class(false, fg, &mut classes)];
                    if let Some(bg) = bg {
                        names.push(class(true, bg, &mut classes));
                    }
                    if style.2 {
                        names.push("bold".into());
                    }
                    let _ = write!(body, "<span class=\"{}\">", names.join(" "));
                } else {
                    let _ = write!(body, "<span style=\"color:#{}", hex(fg));
                    if let Some(bg) = bg {
                        let _ = write!(body, ";background:#{}", hex(bg));
                    }
                    if style.2 {
                        body.push_str(";font-weight:bold");
                    }
                    body.push_str("\">");
                }
                open = Some(style);
            }
            escape(cell.char(), &mut body);
        }
        if open.is_some() {
            body.push_str("</span>");
        }
        body.push('\n');
    }
    let mut out = String::new();
    if options.document {
        out.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
    }
    if options.classes {
        out.push_str("<style>\n");
        for ((background, c), id) in &classes {
            let _ = writeln!(
                out,
                ".dither-text .{}{id}{{{}:#{}}}",
                if *background { "b" } else { "f" },
                if *background { "background" } else { "color" },
                hex(*c)
            );
        }
        out.push_str(".dither-text .bold{font-weight:bold}\n</style>\n");
    }
    if options.document {
        out.push_str("</head>\n<body>\n");
    }
    let _ = write!(
        out,
        "<pre class=\"dither-text\" style=\"font-family:{};line-height:1;background:#{}\">",
        options.font.replace('"', "'"),
        hex(page)
    );
    out.push_str(&body);
    out.push_str("</pre>\n");
    if options.document {
        out.push_str("</body>\n</html>\n");
    }
    out.into_bytes()
}

fn color_value(text: &str) -> Option<Rgb8> {
    Rgb8::parse(text.trim().trim_start_matches('#'))
}

/// `property:value` pairs of a style.
fn styles(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

/// Reads a `<pre>` of coloured `<span>`s, such as [`write`] makes, back into a grid of RGB cells.
pub fn read(html: &str) -> Result<CharGrid, Error> {
    let mut class_colors: BTreeMap<String, (&str, Rgb8)> = BTreeMap::new();
    if let Some(start) = html.find("<style>")
        && let Some(end) = html[start..].find("</style>")
    {
        for rule in html[start + 7..start + end].lines() {
            let Some((selector, body)) = rule.split_once('{') else {
                continue;
            };
            let name = selector.rsplit('.').next().unwrap_or("").trim();
            for (k, v) in styles(body.trim_end_matches('}')) {
                if let Some(c) = color_value(v) {
                    class_colors.insert(name.into(), (if k == "color" { "color" } else { "background" }, c));
                }
            }
        }
    }
    let pre = html.find("<pre").ok_or_else(|| Error::Html("no <pre>".into()))?;
    let open_end = pre
        + html[pre..]
            .find('>')
            .ok_or_else(|| Error::Html("unclosed <pre>".into()))?;
    let pre_tag = &html[pre..open_end];
    let page = attribute(pre_tag, "style")
        .and_then(|s| {
            styles(s)
                .find(|(k, _)| *k == "background")
                .and_then(|(_, v)| color_value(v))
        })
        .unwrap_or(Rgb8::BLACK);
    let close = html[open_end..].find("</pre>").map_or(html.len(), |i| open_end + i);
    let content = &html[open_end + 1..close];

    let mut lines: Vec<Vec<(char, Cell)>> = vec![Vec::new()];
    let mut stack: Vec<Cell> = vec![Cell::new(' ', 0xffffff, rgb_u32(page))];
    let mut i = 0;
    let bytes = content.as_bytes();
    while i < content.len() {
        match bytes[i] {
            b'<' => {
                let end = content[i..].find('>').map_or(content.len(), |e| i + e);
                let tag = &content[i + 1..end];
                if tag.starts_with("/span") {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                } else if tag.starts_with("span") {
                    let mut cell = *stack.last().expect("base");
                    if let Some(style) = attribute(tag, "style") {
                        for (k, v) in styles(style) {
                            match (k, color_value(v)) {
                                ("color", Some(c)) => cell.fg = rgb_u32(c),
                                ("background" | "background-color", Some(c)) => cell.bg = rgb_u32(c),
                                ("font-weight", _) if v == "bold" => cell.ch |= cell_flags::BOLD,
                                _ => {}
                            }
                        }
                    }
                    if let Some(names) = attribute(tag, "class") {
                        for name in names.split_whitespace() {
                            match class_colors.get(name) {
                                Some(("color", c)) => cell.fg = rgb_u32(*c),
                                Some((_, c)) => cell.bg = rgb_u32(*c),
                                None if name == "bold" => cell.ch |= cell_flags::BOLD,
                                None => {}
                            }
                        }
                    }
                    stack.push(cell);
                }
                i = end + 1;
            }
            b'&' => {
                // An entity runs to the next ';' within a few characters; anything else is a literal '&'.
                let named = |e: &usize| {
                    content[i + 1..i + e]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'#')
                };
                let Some(end) = content[i..].find(';').filter(|e| *e <= 10 && named(e)).map(|e| i + e) else {
                    lines
                        .last_mut()
                        .expect("a line")
                        .push(('&', *stack.last().expect("base")));
                    i += 1;
                    continue;
                };
                let entity = &content[i + 1..end];
                let c = match entity {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => '\u{a0}',
                    _ => entity
                        .strip_prefix("#x")
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                        .and_then(char::from_u32)
                        .unwrap_or('\u{fffd}'),
                };
                lines
                    .last_mut()
                    .expect("a line")
                    .push((c, *stack.last().expect("base")));
                i = end + 1;
            }
            b'\n' => {
                lines.push(Vec::new());
                i += 1;
            }
            b'\r' => i += 1,
            _ => {
                let c = content[i..].chars().next().expect("in bounds");
                lines
                    .last_mut()
                    .expect("a line")
                    .push((c, *stack.last().expect("base")));
                i += c.len_utf8();
            }
        }
    }
    if lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    let width = |l: &Vec<(char, Cell)>| {
        l.iter()
            .map(|(c, _)| 1 + u32::from(crate::charset::is_wide(*c)))
            .sum::<u32>()
    };
    let cols = lines.iter().map(width).max().unwrap_or(1).max(1);
    let mut grid = CharGrid::new(cols, (lines.len() as u32).max(1), (8, 16), 0);
    grid.cells.fill(Cell::new(' ', 0xffffff, rgb_u32(page)));
    for (r, line) in lines.iter().enumerate() {
        let mut col = 0;
        for &(c, cell) in line {
            col += put(&mut grid, col, r as u32, c, cell);
        }
    }
    Ok(grid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> CharGrid {
        let mut g = CharGrid::new(5, 2, (8, 16), 0);
        g.cells.fill(Cell::new(' ', 0xffffff, 0x101010));
        g.set(0, 0, Cell::new('<', 0xff0000, 0x101010));
        g.set(1, 0, Cell::new('&', 0xff0000, 0x101010));
        g.set(2, 0, Cell::new('█', 0x00ff00, 0x0000ff));
        g.set(
            3,
            0,
            Cell {
                ch: '中' as u32 | cell_flags::WIDE,
                fg: 0xabcdef,
                bg: 0x101010,
            },
        );
        g.set(
            4,
            0,
            Cell {
                ch: '中' as u32 | cell_flags::CONTINUATION,
                fg: 0xabcdef,
                bg: 0x101010,
            },
        );
        g.set(
            1,
            1,
            Cell {
                ch: 'B' as u32 | cell_flags::BOLD,
                fg: 0xffffff,
                bg: 0x101010,
            },
        );
        g
    }

    #[test]
    fn round_trips_inline_and_with_classes() {
        let g = grid();
        for classes in [false, true] {
            let options = HtmlOptions {
                classes,
                document: true,
                ..HtmlOptions::default()
            };
            let html = String::from_utf8(write(&g, &options)).unwrap();
            assert!(html.contains("&lt;&amp;"));
            let back = read(&html).unwrap();
            assert_eq!(back.cells, g.cells, "classes {classes}\n{html}");
        }
        let loose = read("<pre>a & b&#x41;&#66;</pre>").unwrap();
        assert_eq!(loose.row(0).iter().map(Cell::char).collect::<String>(), "a & bAB");
    }

    #[test]
    fn runs_share_a_span() {
        let html = String::from_utf8(write(&grid(), &HtmlOptions::default())).unwrap();
        assert_eq!(html.matches("color:#ff0000").count(), 1);
    }
}
