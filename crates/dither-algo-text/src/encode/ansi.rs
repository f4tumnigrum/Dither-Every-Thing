//! ANSI escape sequences (ECMA-48 SGR): grids to terminal text in 16, 256 or 24-bit colour, and
//! terminal text (or ANSI art) back to grids through a small terminal emulator.

use std::fmt::Write;

use dither_base::{Cell, CharGrid, cell_flags};
use dither_color::Rgb8;

use super::{LineEnding, drawn, nearest, put};
use crate::color::{AnsiColors, rgb_u32};
use crate::cp437;

/// The colours a terminal is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnsiDepth {
    /// SGR 30–37, 90–97 and their backgrounds.
    Ansi16,
    /// SGR 38;5;n.
    Xterm256,
    /// SGR 38;2;r;g;b.
    #[default]
    Truecolor,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnsiOptions {
    pub depth: AnsiDepth,
    /// Send background colours too.
    pub background: bool,
    /// What indexed cells stand for, and what RGB colours are matched against at lower depths.
    pub colors: AnsiColors,
    pub line_ending: LineEnding,
}

impl Default for AnsiOptions {
    fn default() -> Self {
        Self {
            depth: AnsiDepth::Truecolor,
            background: true,
            colors: AnsiColors::Xterm,
            line_ending: LineEnding::Lf,
        }
    }
}

/// A colour as SGR sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sgr {
    Index(u8),
    Rgb(Rgb8),
}

/// A cell's colours at `options.depth`.
pub fn sgr_colors(cell: &Cell, options: &AnsiOptions, table: &[u32; 256]) -> (Sgr, Sgr) {
    let indexed = cell.has(cell_flags::INDEXED);
    let one = |v: u32| -> Sgr {
        match (options.depth, indexed) {
            (AnsiDepth::Ansi16, true) if v < 16 => Sgr::Index(v as u8),
            (AnsiDepth::Xterm256, true) => Sgr::Index((v & 0xff) as u8),
            (AnsiDepth::Truecolor, _) => Sgr::Rgb(crate::color::resolve(v, indexed, table)),
            (AnsiDepth::Ansi16, _) => Sgr::Index(nearest(crate::color::resolve(v, indexed, table), table, 16)),
            // The first 16 differ between terminals; the cube and grays do not.
            (AnsiDepth::Xterm256, false) => Sgr::Index(16 + nearest(Rgb8::from_u32(v & 0xff_ffff), &table[16..], 240)),
        }
    };
    (one(cell.fg), one(cell.bg))
}

fn push_color(out: &mut String, sgr: Sgr, background: bool) {
    let _ = match sgr {
        Sgr::Index(i) if i < 8 => write!(out, "{}", if background { 40 } else { 30 } + i),
        Sgr::Index(i) if i < 16 => write!(out, "{}", if background { 100 } else { 90 } + i - 8),
        Sgr::Index(i) => write!(out, "{};5;{i}", if background { 48 } else { 38 }),
        Sgr::Rgb(c) => write!(out, "{};2;{};{};{}", if background { 48 } else { 38 }, c.r, c.g, c.b),
    };
}

/// Terminal text: runs of cells with the same style share one SGR, and every line ends with a
/// reset so nothing leaks into the next.
pub fn write(grid: &CharGrid, options: &AnsiOptions) -> Vec<u8> {
    let table = options.colors.table();
    let mut out = String::with_capacity(grid.cells.len() * 4);
    for r in 0..grid.rows {
        let mut state: Option<(Sgr, Option<Sgr>, bool, bool)> = None;
        for (_, cell) in drawn(grid.row(r)) {
            let (fg, bg) = sgr_colors(cell, options, &table);
            let bg = options.background.then_some(bg);
            let style = (fg, bg, cell.has(cell_flags::BOLD), cell.has(cell_flags::BLINK));
            if state != Some(style) {
                let mut params = String::new();
                let sep = |params: &mut String| {
                    if !params.is_empty() {
                        params.push(';');
                    }
                };
                let previous = state;
                if previous.is_some_and(|p| (p.2 && !style.2) || (p.3 && !style.3)) {
                    params.push('0');
                    state = None;
                }
                let previous = state;
                if style.2 && previous.is_none_or(|p| !p.2) {
                    sep(&mut params);
                    params.push('1');
                }
                if style.3 && previous.is_none_or(|p| !p.3) {
                    sep(&mut params);
                    params.push('5');
                }
                if previous.is_none_or(|p| p.0 != fg) {
                    sep(&mut params);
                    push_color(&mut params, fg, false);
                }
                if let Some(bg) = bg
                    && previous.is_none_or(|p| p.1 != Some(bg))
                {
                    sep(&mut params);
                    push_color(&mut params, bg, true);
                }
                let _ = write!(out, "\x1b[{params}m");
                state = Some(style);
            }
            out.push(cell.char());
        }
        if state.is_some() {
            out.push_str("\x1b[0m");
        }
        out.push_str(options.line_ending.as_str());
    }
    out.into_bytes()
}

/// How bytes become characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    /// Code page 437, where bytes below 0x20 other than tab, line feed, carriage return, escape
    /// and end-of-file are glyphs (☺ ♥ ►), as ANSI art uses them.
    Cp437,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseOptions {
    pub encoding: Encoding,
    /// Columns before text wraps; `None` never wraps and takes the longest line.
    pub width: Option<u32>,
    /// Blink selects bright backgrounds (iCE colours) rather than blinking.
    pub ice: bool,
    /// Bold makes the 8 basic foregrounds bright, as ANSI art assumes.
    pub bold_is_bright: bool,
    /// What 16-colour indices stand for when a cell must store RGB.
    pub colors: AnsiColors,
    /// Rows past this are dropped, against runaway files.
    pub max_rows: u32,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            encoding: Encoding::Utf8,
            width: None,
            ice: false,
            bold_is_bright: true,
            colors: AnsiColors::Xterm,
            max_rows: 10_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Color {
    Index(u8),
    Rgb(u32),
}

const MAX_COLUMNS: u32 = 4096;

struct Terminal<'a> {
    options: &'a ParseOptions,
    table: [u32; 256],
    rows: Vec<Vec<Cell>>,
    col: u32,
    row: u32,
    pending_wrap: bool,
    saved: (u32, u32),
    fg: Color,
    bg: Color,
    bold: bool,
    blink: bool,
    reverse: bool,
    widest: u32,
}

impl Terminal<'_> {
    fn width(&self) -> u32 {
        self.options.width.unwrap_or(MAX_COLUMNS).clamp(1, MAX_COLUMNS)
    }

    fn cell(&self) -> Cell {
        let (mut fg, mut bg) = (self.fg, self.bg);
        if let Color::Index(i) = fg
            && self.bold
            && self.options.bold_is_bright
            && i < 8
        {
            fg = Color::Index(i + 8);
        }
        if let Color::Index(i) = bg
            && self.blink
            && self.options.ice
            && i < 8
        {
            bg = Color::Index(i + 8);
        }
        if self.reverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        let mut flags = 0;
        if self.bold {
            flags |= cell_flags::BOLD;
        }
        if self.blink && !self.options.ice {
            flags |= cell_flags::BLINK;
        }
        match (fg, bg) {
            (Color::Index(f), Color::Index(b)) => Cell {
                ch: flags | cell_flags::INDEXED | ' ' as u32,
                fg: u32::from(f),
                bg: u32::from(b),
            },
            _ => {
                let rgb = |c: Color| match c {
                    Color::Index(i) => self.table[usize::from(i)],
                    Color::Rgb(v) => v,
                };
                Cell {
                    ch: flags | ' ' as u32,
                    fg: rgb(fg),
                    bg: rgb(bg),
                }
            }
        }
    }

    fn blank(&self) -> Cell {
        Cell {
            ch: cell_flags::INDEXED | ' ' as u32,
            fg: 7,
            bg: 0,
        }
    }

    fn ensure(&mut self, row: u32, col: u32) {
        let blank = self.blank();
        while self.rows.len() <= row as usize {
            self.rows.push(Vec::new());
        }
        let line = &mut self.rows[row as usize];
        if line.len() <= col as usize {
            line.resize(col as usize + 1, blank);
        }
    }

    fn print(&mut self, c: char) {
        let width = self.width();
        if self.pending_wrap {
            self.pending_wrap = false;
            self.col = 0;
            self.row += 1;
        }
        if self.row >= self.options.max_rows {
            return;
        }
        let wide = crate::charset::is_wide(c);
        if wide && self.col + 1 >= width && width > 1 {
            self.col = 0;
            self.row += 1;
        }
        let mut cell = self.cell();
        cell.ch = (cell.ch & !cell_flags::CODEPOINT) | c as u32;
        self.ensure(self.row, self.col + u32::from(wide));
        if wide {
            cell.ch |= cell_flags::WIDE;
            self.rows[self.row as usize][self.col as usize] = cell;
            self.rows[self.row as usize][self.col as usize + 1] = Cell {
                ch: (cell.ch & !cell_flags::WIDE) | cell_flags::CONTINUATION,
                ..cell
            };
        } else {
            self.rows[self.row as usize][self.col as usize] = cell;
        }
        self.col += 1 + u32::from(wide);
        self.widest = self.widest.max(self.col);
        if self.col >= width {
            self.col = width - 1;
            self.pending_wrap = true;
        }
    }

    fn sgr(&mut self, params: &[u32]) {
        let mut i = 0;
        let params = if params.is_empty() { &[0][..] } else { params };
        while i < params.len() {
            match params[i] {
                0 => {
                    self.fg = Color::Index(7);
                    self.bg = Color::Index(0);
                    self.bold = false;
                    self.blink = false;
                    self.reverse = false;
                }
                1 => self.bold = true,
                5 | 6 => self.blink = true,
                7 => self.reverse = true,
                22 => self.bold = false,
                25 => self.blink = false,
                27 => self.reverse = false,
                v @ 30..=37 => self.fg = Color::Index((v - 30) as u8),
                39 => self.fg = Color::Index(7),
                v @ 40..=47 => self.bg = Color::Index((v - 40) as u8),
                49 => self.bg = Color::Index(0),
                v @ 90..=97 => self.fg = Color::Index((v - 90 + 8) as u8),
                v @ 100..=107 => self.bg = Color::Index((v - 100 + 8) as u8),
                v @ (38 | 48) => {
                    let color = match params.get(i + 1) {
                        Some(5) => {
                            let c = params.get(i + 2).map(|&n| Color::Index(n.min(255) as u8));
                            i += 2;
                            c
                        }
                        Some(2) => {
                            let at = |k: usize| params.get(i + k).copied().unwrap_or(0).min(255);
                            let c = Color::Rgb(at(2) << 16 | at(3) << 8 | at(4));
                            i += 4;
                            Some(c)
                        }
                        _ => None,
                    };
                    if let Some(c) = color {
                        if v == 38 {
                            self.fg = c;
                        } else {
                            self.bg = c;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn csi(&mut self, params: &[u32], private: bool, end: u8) {
        if private {
            return;
        }
        let n = params.first().copied().filter(|&v| v > 0).unwrap_or(1);
        let width = self.width();
        if end != b'm' {
            self.pending_wrap = false;
        }
        match end {
            b'm' => self.sgr(params),
            b'A' => self.row = self.row.saturating_sub(n),
            b'B' => self.row = (self.row + n).min(self.options.max_rows),
            b'C' => self.col = (self.col + n).min(width - 1),
            b'D' => self.col = self.col.saturating_sub(n),
            b'H' | b'f' => {
                let row = params.first().copied().unwrap_or(1).max(1) - 1;
                let col = params.get(1).copied().unwrap_or(1).max(1) - 1;
                self.row = row.min(self.options.max_rows);
                self.col = col.min(width - 1);
            }
            b'J' if params.first() == Some(&2) => {
                self.rows.clear();
                self.row = 0;
                self.col = 0;
            }
            b'K' => {
                if let Some(line) = self.rows.get_mut(self.row as usize) {
                    line.truncate(self.col as usize);
                }
            }
            b's' => self.saved = (self.col, self.row),
            b'u' => (self.col, self.row) = self.saved,
            _ => {}
        }
    }

    fn control(&mut self, byte: u8) -> bool {
        match byte {
            b'\r' => {
                self.col = 0;
                self.pending_wrap = false;
            }
            b'\n' => {
                self.col = 0;
                self.row += 1;
                self.pending_wrap = false;
            }
            b'\t' => {
                self.col = ((self.col / 8 + 1) * 8).min(self.width() - 1);
            }
            0x08 => self.col = self.col.saturating_sub(1),
            _ => return false,
        }
        true
    }
}

/// Reads terminal text or ANSI art into a grid. Unknown escape sequences are skipped; 0x1A ends
/// the text (what follows is SAUCE).
pub fn parse(bytes: &[u8], options: &ParseOptions) -> CharGrid {
    let mut t = Terminal {
        options,
        table: options.colors.table(),
        rows: Vec::new(),
        col: 0,
        row: 0,
        pending_wrap: false,
        saved: (0, 0),
        fg: Color::Index(7),
        bg: Color::Index(0),
        bold: false,
        blink: false,
        reverse: false,
        widest: 0,
    };
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1a {
            break;
        }
        if b == 0x1b {
            if bytes.get(i + 1) == Some(&b'[') {
                let mut j = i + 2;
                let private = matches!(bytes.get(j), Some(b'?' | b'=' | b'>'));
                if private {
                    j += 1;
                }
                let mut params = Vec::new();
                let mut current: Option<u32> = None;
                while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                    match bytes[j] {
                        d @ b'0'..=b'9' => {
                            current = Some(
                                current
                                    .unwrap_or(0)
                                    .saturating_mul(10)
                                    .saturating_add(u32::from(d - b'0')),
                            );
                        }
                        b';' | b':' => params.push(current.take().unwrap_or(0)),
                        _ => {}
                    }
                    j += 1;
                }
                if let Some(v) = current {
                    params.push(v);
                }
                if let Some(&end) = bytes.get(j) {
                    t.csi(&params, private, end);
                }
                i = j + 1;
            } else {
                i += 2;
            }
            continue;
        }
        if t.control(b) {
            i += 1;
            continue;
        }
        match options.encoding {
            Encoding::Cp437 => {
                t.print(cp437::decode(b));
                i += 1;
            }
            Encoding::Utf8 => {
                let len = match b {
                    0x00..=0x7f => 1,
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                let end = (i + len).min(bytes.len());
                match std::str::from_utf8(&bytes[i..end]).ok().and_then(|s| s.chars().next()) {
                    Some(c) if !c.is_control() => {
                        t.print(c);
                        i = end;
                    }
                    Some(_) => i = end,
                    None => {
                        t.print('\u{fffd}');
                        i += 1;
                    }
                }
            }
        }
    }
    let used = t.rows.iter().map(Vec::len).max().unwrap_or(0) as u32;
    let cols = options.width.unwrap_or(used.max(t.widest)).clamp(1, MAX_COLUMNS);
    // A trailing line break leaves an empty last row, which is not part of the picture.
    while t.rows.last().is_some_and(Vec::is_empty) {
        t.rows.pop();
    }
    let rows = (t.rows.len() as u32).max(1);
    let mut grid = CharGrid::new(cols, rows, (8, 16), 0);
    let blank = t.blank();
    grid.cells.fill(blank);
    for (r, line) in t.rows.iter().enumerate() {
        for (c, cell) in line.iter().enumerate().take(cols as usize) {
            grid.set(c as u32, r as u32, *cell);
        }
    }
    grid
}

/// Text in one colour: each line of `text` on a row, wide characters taking two cells.
pub fn from_text(text: &str, fg: Rgb8, bg: Rgb8) -> CharGrid {
    let lines: Vec<&str> = text.lines().collect();
    let width = |l: &str| {
        l.chars()
            .map(|c| 1 + u32::from(crate::charset::is_wide(c)))
            .sum::<u32>()
    };
    let cols = lines.iter().map(|l| width(l)).max().unwrap_or(0).max(1);
    let mut grid = CharGrid::new(cols, (lines.len() as u32).max(1), (8, 16), 0);
    let cell = Cell::new(' ', rgb_u32(fg), rgb_u32(bg));
    grid.cells.fill(cell);
    for (r, line) in lines.iter().enumerate() {
        let mut col = 0;
        for c in line.chars() {
            col += put(&mut grid, col, r as u32, c, cell);
        }
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> CharGrid {
        let mut g = CharGrid::new(4, 2, (8, 16), 0);
        g.set(0, 0, Cell::new('█', 0xff0000, 0x000000));
        g.set(1, 0, Cell::new('▀', 0xff0000, 0x0000ff));
        g.set(2, 0, Cell::new('a', 0x00ff00, 0x0000ff));
        g.set(3, 0, Cell::new('b', 0x00ff00, 0x0000ff));
        g.set(
            0,
            1,
            Cell {
                ch: '中' as u32 | cell_flags::WIDE,
                fg: 0x123456,
                bg: 0x654321,
            },
        );
        g.set(
            1,
            1,
            Cell {
                ch: '中' as u32 | cell_flags::CONTINUATION,
                fg: 0x123456,
                bg: 0x654321,
            },
        );
        g.set(
            2,
            1,
            Cell {
                ch: 'x' as u32 | cell_flags::BOLD,
                fg: 0xffffff,
                bg: 0,
            },
        );
        g.set(3, 1, Cell::new('y', 0xffffff, 0));
        g
    }

    #[test]
    fn truecolor_runs_merge_and_lines_reset() {
        let text = String::from_utf8(write(&grid(), &AnsiOptions::default())).unwrap();
        let first = text.lines().next().unwrap();
        assert_eq!(
            first,
            "\x1b[38;2;255;0;0;48;2;0;0;0m█\x1b[48;2;0;0;255m▀\x1b[38;2;0;255;0mab\x1b[0m"
        );
        assert!(
            text.lines()
                .nth(1)
                .unwrap()
                .contains("\x1b[0;38;2;255;255;255;48;2;0;0;0my")
        );
    }

    #[test]
    fn round_trips_at_every_depth() {
        let g = grid();
        let back = parse(&write(&g, &AnsiOptions::default()), &ParseOptions::default());
        assert_eq!(back.cells, g.cells);

        // At 16 colours, cells come back as the indices they were sent as.
        let options = AnsiOptions {
            depth: AnsiDepth::Ansi16,
            ..AnsiOptions::default()
        };
        let mut indexed = g.clone();
        for c in &mut indexed.cells {
            c.ch |= cell_flags::INDEXED;
            c.fg %= 16;
            c.bg %= 8;
        }
        let parsed = parse(
            &write(&indexed, &options),
            &ParseOptions {
                bold_is_bright: false,
                ..ParseOptions::default()
            },
        );
        assert_eq!(parsed.cells, indexed.cells);

        let options = AnsiOptions {
            depth: AnsiDepth::Xterm256,
            ..AnsiOptions::default()
        };
        let parsed = parse(&write(&g, &options), &ParseOptions::default());
        assert!(parsed.cells.iter().all(|c| c.has(cell_flags::INDEXED)));
        assert_eq!(parsed.get(0, 0).fg, 196);
        assert_eq!(parsed.get(1, 0).bg, 21);
    }

    #[test]
    fn the_terminal_wraps_moves_and_saves() {
        let text = b"abc\x1b[2Cd\x1b[s\r\nxy\x1b[uz\x1b[1;1HQ";
        let g = parse(
            text,
            &ParseOptions {
                width: Some(5),
                ..ParseOptions::default()
            },
        );
        let row = |r: u32| g.row(r).iter().map(Cell::char).collect::<String>();
        // 'd' lands in the last column; restoring the saved cursor puts 'z' over it.
        assert_eq!(row(0), "Qbc z");
        assert_eq!(row(1), "xy   ");
        // A full row followed by a line break does not leave an empty row between (pending wrap),
        // and a full row without one wraps.
        let g = parse(
            b"12345\r\n678",
            &ParseOptions {
                width: Some(5),
                ..ParseOptions::default()
            },
        );
        assert_eq!(g.rows, 2);
        let g = parse(
            b"12345678",
            &ParseOptions {
                width: Some(5),
                ..ParseOptions::default()
            },
        );
        assert_eq!((g.rows, g.get(0, 1).char()), (2, '6'));
    }
}
