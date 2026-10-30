//! ANSI art files (`.ans`): code page 437 text with 16-colour escape codes, conventionally 80
//! columns, and a SAUCE record (Standard Architecture for Universal Comment Extensions, ACiD
//! Productions, 1994) with title, author, size, font and the iCE-colour flag.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::{LazyLock, Mutex};

use dither_base::{Cell, CharGrid, cell_flags};

use super::ansi::{self, Encoding, ParseOptions};
use super::{colors, drawn, nearest};
use crate::color::AnsiColors;
use crate::{cp437, procedural};

/// A SAUCE record, as far as character art uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sauce {
    pub title: String,
    pub author: String,
    pub group: String,
    /// `CCYYMMDD`.
    pub date: String,
    /// 1 for character art.
    pub data_type: u8,
    /// 1 for ANSi.
    pub file_type: u8,
    /// Columns.
    pub width: u16,
    /// Lines.
    pub height: u16,
    /// Blink means bright backgrounds.
    pub ice: bool,
    /// 0 unset, 1 eight-pixel, 2 nine-pixel letter spacing.
    pub letter_spacing: u8,
    /// 0 unset, 1 stretched to the legacy 4:3 display, 2 square pixels.
    pub aspect: u8,
    /// The font, such as `IBM VGA`.
    pub font: String,
    pub comments: Vec<String>,
}

impl Default for Sauce {
    fn default() -> Self {
        Self {
            title: String::new(),
            author: String::new(),
            group: String::new(),
            date: String::new(),
            data_type: 1,
            file_type: 1,
            width: 80,
            height: 0,
            ice: true,
            letter_spacing: 0,
            aspect: 0,
            font: "IBM VGA".into(),
            comments: Vec::new(),
        }
    }
}

const RECORD: usize = 128;
const COMMENT: usize = 64;

fn text(bytes: &[u8]) -> String {
    let s: String = bytes
        .iter()
        .map(|&b| if b == 0 { ' ' } else { cp437::decode(b) })
        .collect();
    s.trim_end().to_owned()
}

fn field(out: &mut Vec<u8>, s: &str, len: usize, pad: u8) {
    let mut bytes: Vec<u8> = s.chars().map(|c| cp437::encode(c).unwrap_or(b'?')).take(len).collect();
    bytes.resize(len, pad);
    out.extend_from_slice(&bytes);
}

impl Sauce {
    /// The record at the end of `bytes`, and where the art itself ends.
    pub fn read(bytes: &[u8]) -> Option<(Self, usize)> {
        let at = bytes.len().checked_sub(RECORD)?;
        let r = &bytes[at..];
        if &r[..5] != b"SAUCE" {
            return None;
        }
        let u16_at = |i: usize| u16::from_le_bytes([r[i], r[i + 1]]);
        let count = usize::from(r[104]);
        let flags = r[105];
        let mut end = at;
        let mut comments = Vec::new();
        if count > 0
            && let Some(start) = at.checked_sub(5 + count * COMMENT)
            && &bytes[start..start + 5] == b"COMNT"
        {
            comments = bytes[start + 5..at].chunks(COMMENT).map(text).collect();
            end = start;
        }
        if end > 0 && bytes[end - 1] == 0x1a {
            end -= 1;
        }
        Some((
            Self {
                title: text(&r[7..42]),
                author: text(&r[42..62]),
                group: text(&r[62..82]),
                date: text(&r[82..90]),
                data_type: r[94],
                file_type: r[95],
                width: u16_at(96),
                height: u16_at(98),
                ice: flags & 1 != 0,
                letter_spacing: flags >> 1 & 3,
                aspect: flags >> 3 & 3,
                font: text(&r[106..128]),
                comments,
            },
            end,
        ))
    }

    /// The end-of-file mark, comments and record, for a file whose art is `file_size` bytes.
    pub fn write(&self, file_size: usize, out: &mut Vec<u8>) {
        out.push(0x1a);
        let comments: Vec<&String> = self.comments.iter().take(255).collect();
        if !comments.is_empty() {
            out.extend_from_slice(b"COMNT");
            for c in &comments {
                field(out, c, COMMENT, b' ');
            }
        }
        out.extend_from_slice(b"SAUCE00");
        field(out, &self.title, 35, b' ');
        field(out, &self.author, 20, b' ');
        field(out, &self.group, 20, b' ');
        field(out, &self.date, 8, b' ');
        out.extend_from_slice(&u32::try_from(file_size).unwrap_or(u32::MAX).to_le_bytes());
        out.push(self.data_type);
        out.push(self.file_type);
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.push(comments.len() as u8);
        out.push(u8::from(self.ice) | (self.letter_spacing & 3) << 1 | (self.aspect & 3) << 3);
        field(out, &self.font, 22, 0);
    }
}

/// Reads an `.ans` file: the art at the SAUCE width (80 without one), with the SAUCE record.
pub fn read(bytes: &[u8]) -> (CharGrid, Option<Sauce>) {
    let sauce = Sauce::read(bytes);
    let (art, width, ice) = match &sauce {
        Some((s, end)) => (&bytes[..*end], if s.width > 0 { u32::from(s.width) } else { 80 }, s.ice),
        None => (bytes, 80, false),
    };
    let options = ParseOptions {
        encoding: Encoding::Cp437,
        width: Some(width),
        ice,
        bold_is_bright: true,
        colors: AnsiColors::Vga,
        ..ParseOptions::default()
    };
    let mut grid = ansi::parse(art, &options);
    if let Some((s, _)) = &sauce
        && s.height > 0
        && u32::from(s.height) > grid.rows
    {
        let blank = Cell {
            ch: cell_flags::INDEXED | ' ' as u32,
            fg: 7,
            bg: 0,
        };
        grid.cells.resize(grid.cols as usize * usize::from(s.height), blank);
        grid.rows = u32::from(s.height);
    }
    (grid, sauce.map(|(s, _)| s))
}

/// How to write an `.ans` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnsOptions {
    /// The record to append; its width, height and iCE flag are set from the grid and `ice`.
    pub sauce: Sauce,
    /// Bright backgrounds through blink, which only viewers honouring iCE colours show.
    pub ice: bool,
    /// What RGB cells are matched against, and what indexed ones stand for.
    pub colors: AnsiColors,
}

/// The closest code page 437 character for characters it lacks: mosaics become the block or
/// shade of closest coverage, the rest `?`.
fn fallback(c: char) -> u8 {
    static CACHE: LazyLock<Mutex<HashMap<char, u8>>> = LazyLock::new(Default::default);
    if let Some(&b) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&c) {
        return b;
    }
    let byte = match procedural::shape(c, 8, 16) {
        Some(shape) => {
            let target = shape.coverage(8, 16);
            [0x20u8, 0xdf, 0xdc, 0xdd, 0xde, 0xdb, 0xb0, 0xb1, 0xb2]
                .into_iter()
                .map(|b| {
                    let cov = procedural::shape(cp437::decode(b), 8, 16)
                        .expect("blocks are drawn")
                        .coverage(8, 16);
                    let e: f32 = cov.iter().zip(&target).map(|(a, t)| (a - t) * (a - t)).sum();
                    (b, e)
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(b'?', |(b, _)| b)
        }
        None => b'?',
    };
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(c, byte);
    byte
}

/// A cell's colours as the 16 ANSI-art indices (bright foregrounds through bold).
fn indices(cell: &Cell, options: &AnsOptions, table: &[u32; 256]) -> (u8, u8) {
    let limit = if options.ice { 16 } else { 8 };
    let indexed = cell.has(cell_flags::INDEXED);
    let fg = if indexed && cell.fg < 16 {
        cell.fg as u8
    } else {
        nearest(colors(cell, table).0, table, 16)
    };
    let bg = if indexed && cell.bg < limit {
        cell.bg as u8
    } else {
        nearest(colors(cell, table).1, table, limit as usize)
    };
    (fg, bg)
}

/// Writes `grid` as an `.ans` file: code page 437, 16 colours, a SAUCE record. Rows as wide as
/// the art wrap by themselves, as viewers expect; shorter ones end with CR LF.
pub fn write(grid: &CharGrid, options: &AnsOptions) -> Vec<u8> {
    let table = options.colors.table();
    let mut out = Vec::with_capacity(grid.cells.len() * 2);
    out.extend_from_slice(b"\x1b[0m");
    let mut state: Option<(u8, u8)> = None;
    for r in 0..grid.rows {
        let row = grid.row(r);
        // Trailing spaces on black need not be written.
        let mut last = row.len();
        while last > 0 {
            let cell = &row[last - 1];
            let (_, bg) = indices(cell, options, &table);
            if (cell.char() == ' ' || cell.char() == '\u{a0}') && bg == 0 && !cell.has(cell_flags::CONTINUATION) {
                last -= 1;
            } else {
                break;
            }
        }
        for (_, cell) in drawn(&row[..last]) {
            let (fg, bg) = indices(cell, options, &table);
            if state != Some((fg, bg)) {
                let mut params = String::from("0");
                if fg >= 8 {
                    params.push_str(";1");
                }
                if bg >= 8 {
                    params.push_str(";5");
                }
                let _ = write!(params, ";{};{}", 30 + fg % 8, 40 + bg % 8);
                out.extend_from_slice(format!("\x1b[{params}m").as_bytes());
                state = Some((fg, bg));
            }
            let c = cell.char();
            out.push(
                cp437::encode(c)
                    .filter(|&b| b >= 0x20 || !matches!(b, 0x0a | 0x0d | 0x1a | 0x1b | 0x09 | 0x08))
                    .unwrap_or_else(|| fallback(c)),
            );
        }
        if last < row.len() || r + 1 == grid.rows {
            if state.is_some_and(|s| s.1 != 0) {
                out.extend_from_slice(b"\x1b[0m");
                state = None;
            }
            if r + 1 < grid.rows {
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    out.extend_from_slice(b"\x1b[0m");
    let size = out.len();
    let sauce = Sauce {
        width: u16::try_from(grid.cols).unwrap_or(u16::MAX),
        height: u16::try_from(grid.rows).unwrap_or(u16::MAX),
        ice: options.ice,
        ..options.sauce.clone()
    };
    sauce.write(size, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sauce_round_trips() {
        let sauce = Sauce {
            title: "Test piece".into(),
            author: "someone".into(),
            group: "dither".into(),
            date: "20261030".into(),
            width: 80,
            height: 25,
            ice: true,
            letter_spacing: 2,
            aspect: 1,
            comments: vec!["first comment".into(), "second".into()],
            ..Sauce::default()
        };
        let mut bytes = b"art".to_vec();
        sauce.write(3, &mut bytes);
        let (back, end) = Sauce::read(&bytes).unwrap();
        assert_eq!(back, sauce);
        assert_eq!(end, 3);
    }

    #[test]
    fn ans_files_round_trip_with_ice_colours() {
        let mut grid = CharGrid::new(80, 3, (8, 16), 0);
        let blank = Cell {
            ch: cell_flags::INDEXED | ' ' as u32,
            fg: 7,
            bg: 0,
        };
        grid.cells.fill(blank);
        for col in 0..80 {
            let c = ['░', '▒', '▓', '█', '▀', '▄', 'é', '╬'][col as usize % 8];
            grid.set(
                col,
                0,
                Cell {
                    ch: cell_flags::INDEXED | c as u32,
                    fg: col % 16,
                    bg: (col / 5) % 16,
                },
            );
        }
        grid.set(
            3,
            1,
            Cell {
                ch: cell_flags::INDEXED | 'A' as u32,
                fg: 14,
                bg: 1,
            },
        );
        grid.set(
            79,
            2,
            Cell {
                ch: cell_flags::INDEXED | '☺' as u32,
                fg: 15,
                bg: 12,
            },
        );
        let options = AnsOptions {
            ice: true,
            colors: AnsiColors::Vga,
            sauce: Sauce {
                title: "round trip".into(),
                ..Sauce::default()
            },
        };
        let bytes = write(&grid, &options);
        let (back, sauce) = read(&bytes);
        let sauce = sauce.unwrap();
        assert_eq!((sauce.width, sauce.height, sauce.ice), (80, 3, true));
        assert_eq!(sauce.title, "round trip");
        assert_eq!((back.cols, back.rows), (80, 3));
        for (i, (a, b)) in back.cells.iter().zip(&grid.cells).enumerate() {
            assert_eq!(a.char(), b.char(), "cell {i}");
            assert_eq!((a.fg, a.bg), (b.fg, b.bg), "cell {i}");
        }
    }

    #[test]
    fn characters_outside_cp437_fall_back_to_blocks() {
        let mut grid = CharGrid::new(2, 1, (8, 16), 0);
        grid.set(0, 0, Cell::new(crate::mosaic::sextant(0b010101), 0xffffff, 0));
        grid.set(1, 0, Cell::new('▇', 0xffffff, 0));
        let (back, _) = read(&write(&grid, &AnsOptions::default()));
        assert_eq!(back.get(0, 0).char(), '▌');
        assert_eq!(back.get(1, 0).char(), '█');
    }
}
