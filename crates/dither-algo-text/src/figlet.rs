//! FIGlet fonts (`.flf`, FIGfont 2) and rendering text with them, with the kerning and smushing
//! rules of the FIGfont specification (Cowan & Burton, 1996–97). Only horizontal layout: lines of
//! text are stacked without vertical smushing.
//!
//! No `.flf` ships with the engine; fonts come in as assets.

use std::collections::BTreeMap;

use crate::Error;
use crate::font::BitmapFont;

/// How characters join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    /// Each character at its full width.
    Full,
    /// Moved together until they touch.
    Kerning,
    /// Moved one column further, where overlapping sub-characters combine by the font's rules.
    #[default]
    Smushing,
}

/// A parsed FIGfont.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FigFont {
    pub height: usize,
    pub baseline: usize,
    hardblank: char,
    /// The font's horizontal smushing rules (bits 1–32 of the full layout), and whether it smushes.
    rules: u32,
    smush: bool,
    kern: bool,
    glyphs: BTreeMap<char, Vec<Vec<char>>>,
    pub comment: String,
}

fn bad(line: usize, problem: impl Into<String>) -> Error {
    Error::Figlet {
        line: line + 1,
        problem: problem.into(),
    }
}

impl FigFont {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let lines: Vec<&str> = text.lines().collect();
        let header = lines.first().ok_or_else(|| bad(0, "empty"))?;
        if !header.starts_with("flf2a") {
            return Err(bad(0, "not a FIGfont (no flf2a signature)"));
        }
        let hardblank = header[5..].chars().next().ok_or_else(|| bad(0, "no hardblank"))?;
        let fields: Vec<i64> = header[5 + hardblank.len_utf8()..]
            .split_whitespace()
            .map(|f| f.parse().map_err(|_| bad(0, format!("bad number {f:?}"))))
            .collect::<Result<_, _>>()?;
        if fields.len() < 5 {
            return Err(bad(
                0,
                "header needs height, baseline, max length, layout and comment lines",
            ));
        }
        let height = usize::try_from(fields[0])
            .ok()
            .filter(|&h| (1..=256).contains(&h))
            .ok_or_else(|| bad(0, "height"))?;
        let baseline = usize::try_from(fields[1]).unwrap_or(height).clamp(1, height);
        let old_layout = fields[3];
        let comments = usize::try_from(fields[4]).map_err(|_| bad(0, "comment lines"))?;
        let full_layout = fields.get(6).copied();
        // The full layout when given; else from the old one: -1 full width, 0 kerning, else smushing rules.
        let (rules, smush, kern) = match full_layout {
            Some(full) => {
                let full = full as u32;
                ((full & 63), full & 128 != 0, full & 64 != 0)
            }
            None => match old_layout {
                -1 => (0, false, false),
                0 => (0, false, true),
                v => ((v as u32) & 63, true, false),
            },
        };
        let comment = lines
            .iter()
            .skip(1)
            .take(comments)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        let mut at = 1 + comments;
        let mut glyphs = BTreeMap::new();
        let read_glyph = |at: &mut usize| -> Result<Option<Vec<Vec<char>>>, Error> {
            if *at + height > lines.len() {
                return Ok(None);
            }
            let mut rows = Vec::with_capacity(height);
            for k in 0..height {
                let line = lines[*at + k].trim_end();
                let end = line.chars().last().ok_or_else(|| bad(*at + k, "empty glyph line"))?;
                let body = line.trim_end_matches(end);
                rows.push(body.chars().collect());
            }
            *at += height;
            Ok(Some(rows))
        };
        // The required characters: ASCII 32–126, then the seven Deutsch ones.
        let required = (32u32..=126).chain([196, 214, 220, 228, 246, 252, 223]);
        for code in required {
            match read_glyph(&mut at)? {
                Some(g) => {
                    glyphs.insert(char::from_u32(code).expect("valid"), g);
                }
                None if code > 126 => break,
                None => return Err(bad(at, format!("missing character {code}"))),
            }
        }
        // Code-tagged characters: a line with the code (decimal, 0x hex or 0 octal), then the glyph.
        while at < lines.len() {
            let tag = lines[at].split_whitespace().next().unwrap_or("");
            at += 1;
            let code = if let Some(hex) = tag.strip_prefix("0x").or_else(|| tag.strip_prefix("0X")) {
                i64::from_str_radix(hex, 16).ok()
            } else if tag.len() > 1 && tag.starts_with('0') {
                i64::from_str_radix(&tag[1..], 8).ok()
            } else {
                tag.parse().ok()
            };
            let Some(glyph) = read_glyph(&mut at)? else {
                break;
            };
            if let Some(c) = code.and_then(|c| u32::try_from(c).ok()).and_then(char::from_u32) {
                glyphs.insert(c, glyph);
            }
        }
        Ok(Self {
            height,
            baseline,
            hardblank,
            rules,
            smush,
            kern,
            glyphs,
            comment,
        })
    }

    /// Big letters from a bitmap font, one sub-character per pixel: `█` with `rows_per_char` 1,
    /// or `▀ ▄ █` stacking two pixel rows into one character with 2. Fits by kerning.
    pub fn from_bitmap(font: &BitmapFont, rows_per_char: usize) -> Self {
        let pair = rows_per_char.clamp(1, 2);
        let height = (font.height as usize).div_ceil(pair);
        let mut glyphs = BTreeMap::new();
        for c in font.chars() {
            let Some(g) = font.glyph(c) else { continue };
            let w = g.width as usize;
            let at = |x: usize, y: usize| y < font.height as usize && g.pixels[y * w + x] != 0;
            // Trim blank columns on both sides, keeping a one-column gap after each letter.
            let used: Vec<usize> = (0..w)
                .filter(|&x| (0..font.height as usize).any(|y| at(x, y)))
                .collect();
            let (first, last) = match (used.first(), used.last()) {
                (Some(&a), Some(&b)) => (a, b + 1),
                _ => (0, (w / 2).max(1)),
            };
            let rows: Vec<Vec<char>> = (0..height)
                .map(|r| {
                    let mut row: Vec<char> = (first..last)
                        .map(|x| {
                            let top = at(x, r * pair);
                            let bottom = pair == 2 && at(x, r * pair + 1);
                            match (top, bottom, pair) {
                                (true, _, 1) => '█',
                                (true, true, _) => '█',
                                (true, false, _) => '▀',
                                (false, true, _) => '▄',
                                _ => ' ',
                            }
                        })
                        .collect();
                    // A hardblank, which kerning does not close up.
                    row.push('$');
                    row
                })
                .collect();
            glyphs.insert(c, rows);
        }
        Self {
            height,
            baseline: height,
            hardblank: '$',
            rules: 0,
            smush: false,
            kern: true,
            glyphs,
            comment: format!("{} as big letters", font.name),
        }
    }

    /// The fit the font asks for.
    pub fn default_fit(&self) -> Fit {
        if self.smush {
            Fit::Smushing
        } else if self.kern {
            Fit::Kerning
        } else {
            Fit::Full
        }
    }

    /// `text` as lines of FIGcharacters, each text line `height` rows; tabs and characters the font
    /// lacks become spaces (or are dropped when the font has no space).
    pub fn render(&self, text: &str, fit: Fit) -> Vec<String> {
        let mut out = Vec::new();
        for line in text.lines() {
            let mut rows: Vec<Vec<char>> = vec![Vec::new(); self.height];
            let mut previous = 0;
            for c in line.chars() {
                let c = if c == '\t' { ' ' } else { c };
                let Some(glyph) = self.glyphs.get(&c).or_else(|| self.glyphs.get(&' ')) else {
                    continue;
                };
                self.append(&mut rows, glyph, fit, previous);
                previous = glyph.iter().map(Vec::len).max().unwrap_or(0);
            }
            out.extend(rows.into_iter().map(|r| {
                r.into_iter()
                    .map(|c| if c == self.hardblank { ' ' } else { c })
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            }));
        }
        out
    }

    /// How far `glyph` can move left onto `rows`, computed per row as FIGlet's `smushamt` does:
    /// the blank columns between the two, one more where the facing sub-characters smush, at most
    /// the glyph's width.
    fn overlap(&self, rows: &[Vec<char>], glyph: &[Vec<char>], fit: Fit, widths: (usize, usize)) -> usize {
        if fit == Fit::Full {
            return 0;
        }
        let mut best = widths.1;
        for (row, g) in rows.iter().zip(glyph) {
            let last = row.iter().rposition(|&c| c != ' ');
            let first = g.iter().position(|&c| c != ' ');
            let leading = first.unwrap_or(g.len());
            let mut amount = match last {
                Some(i) => leading + row.len() - 1 - i,
                None => leading + row.len(),
            };
            if let (Some(i), Some(j)) = (last, first)
                && fit == Fit::Smushing
                && self.smushed(row[i], g[j], widths, true).is_some()
            {
                amount += 1;
            }
            best = best.min(amount);
        }
        best
    }

    fn append(&self, rows: &mut [Vec<char>], glyph: &[Vec<char>], fit: Fit, previous: usize) {
        let width = glyph.iter().map(Vec::len).max().unwrap_or(0);
        let overlap = self.overlap(rows, glyph, fit, (previous, width));
        for (row, g) in rows.iter_mut().zip(glyph) {
            let len = row.len();
            for (k, &c) in g.iter().enumerate() {
                if k < overlap {
                    // Columns that would fall left of the line are blank and dropped.
                    if let Some(at) = (len + k).checked_sub(overlap) {
                        row[at] = self
                            .smushed(row[at], c, (previous, width), fit == Fit::Smushing)
                            .unwrap_or(c);
                    }
                } else {
                    row.push(c);
                }
            }
        }
    }

    /// The character two overlapping sub-characters become, if they may smush.
    /// `widths` are those of the previous and the current character: FIGlet never smushes
    /// characters narrower than two columns. `smush` asks for smushing even when the font only
    /// kerns, by its rules or, without any, universally.
    fn smushed(&self, l: char, r: char, widths: (usize, usize), smush: bool) -> Option<char> {
        let hb = self.hardblank;
        if l == ' ' {
            return Some(r);
        }
        if r == ' ' {
            return Some(l);
        }
        if !smush || widths.0 < 2 || widths.1 < 2 {
            return None;
        }
        if self.rules == 0 {
            // Universal smushing: the later character wins; a hardblank gives way to the other.
            return Some(if r == hb { l } else { r });
        }
        let rule = |bit: u32| self.rules & bit != 0;
        if rule(32) && l == hb && r == hb {
            return Some(hb);
        }
        if l == hb || r == hb {
            return None;
        }
        if rule(1) && l == r {
            return Some(l);
        }
        if rule(2) {
            const UNDERSCORE: &str = "|/\\[]{}()<>";
            if l == '_' && UNDERSCORE.contains(r) {
                return Some(r);
            }
            if r == '_' && UNDERSCORE.contains(l) {
                return Some(l);
            }
        }
        if rule(4) {
            let class = |c: char| match c {
                '|' => Some(1),
                '/' | '\\' => Some(2),
                '[' | ']' => Some(3),
                '{' | '}' => Some(4),
                '(' | ')' => Some(5),
                '<' | '>' => Some(6),
                _ => None,
            };
            if let (Some(a), Some(b)) = (class(l), class(r))
                && a != b
            {
                return Some(if a > b { l } else { r });
            }
        }
        if rule(8) {
            match (l, r) {
                ('[', ']') | (']', '[') | ('{', '}') | ('}', '{') | ('(', ')') | (')', '(') => return Some('|'),
                _ => {}
            }
        }
        if rule(16) {
            match (l, r) {
                ('/', '\\') => return Some('|'),
                ('\\', '/') => return Some('Y'),
                ('>', '<') => return Some('X'),
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny font: 3 rows, hardblank `$`, smushing rules 1 (equal) and 2 (underscore), and only a
    /// few real glyphs; the rest of the required set is blank.
    fn font() -> String {
        let mut s = String::from("flf2a$ 3 2 6 3 1 0 131\nA test font.\n");
        for code in 32u32..=126 {
            let rows = match char::from_u32(code).unwrap() {
                ' ' => ["$", "$", "$"],
                'H' => ["| |", "|-|", "| |"],
                'I' => ["|", "|", "|"],
                'L' => ["| ", "| ", "|_"],
                '_' => ["  ", "  ", "__"],
                _ => ["", "", ""],
            };
            s.push_str(&format!("{}@\n{}@\n{}@@\n", rows[0], rows[1], rows[2]));
        }
        // The seven required Deutsch characters, blank.
        for _ in 0..7 {
            s.push_str("@\n@\n@@\n");
        }
        s.push_str("0x263A  smiley\n:)@\n  @\n  @@\n");
        s
    }

    #[test]
    fn bitmap_fonts_make_big_letters() {
        let crate::font::Font::Bitmap(font) = crate::font::Font::builtin() else {
            unreachable!("the built-in font is a bitmap")
        };
        let big = FigFont::from_bitmap(&font, 2);
        assert_eq!(big.height, 4);
        let lines = big.render("I", Fit::Kerning);
        // font8x8's I: a bar on top, a stem, a bar at the bottom, two pixel rows per line.
        assert_eq!(lines, vec!["▀██▀", " ██", " ██", "▀▀▀▀"]);
        assert_eq!(big.render("II", Fit::Kerning)[0], "▀██▀ ▀██▀");
    }

    #[test]
    fn parses_header_glyphs_and_tags() {
        let f = FigFont::parse(&font()).unwrap();
        assert_eq!((f.height, f.baseline), (3, 2));
        assert_eq!(f.comment, "A test font.");
        assert_eq!(f.default_fit(), Fit::Smushing);
        assert_eq!(f.glyphs[&'H'][1], "|-|".chars().collect::<Vec<_>>());
        assert!(f.glyphs.contains_key(&'☺'));
    }

    #[test]
    fn full_width_kerning_and_smushing() {
        let f = FigFont::parse(&font()).unwrap();
        assert_eq!(f.render("HL", Fit::Full), vec!["| ||", "|-||", "| ||_"]);
        assert_eq!(f.render("HL", Fit::Kerning), vec!["| ||", "|-||", "| ||_"]);
        // Smushing merges the facing | by the equal-character rule.
        assert_eq!(f.render("HL", Fit::Smushing), vec!["| |", "|-|", "| |_"]);
        // Characters one column wide never smush.
        assert_eq!(f.render("HI", Fit::Smushing), vec!["| ||", "|-||", "| ||"]);
        // The underscore rule: _ under | becomes |.
        assert_eq!(f.render("_L", Fit::Smushing), vec![" |", " |", "_|_"]);
        // Hardblanks print as spaces but keep their column.
        assert_eq!(f.render("I I", Fit::Smushing), vec!["| |", "| |", "| |"]);
        assert_eq!(f.render("H\nI", Fit::Full).len(), 6);
    }
}
