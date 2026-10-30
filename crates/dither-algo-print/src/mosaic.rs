//! Physical mosaics: fuse beads, brick studs, cross-stitch. An image becomes a grid of colours from
//! a real product range, a chart with a symbol per colour, and a bill of materials.
//!
//! Colour tables ship only where a public source with a permissive licence exists (the bead tables
//! below). Brick and floss ranges have no such source we could cite, so they come in as user
//! palettes through [`MosaicPalette::parse`].

use dither_algo_halftone::{Diffusion, Kernel, Map, Method, Quantize, dither};
use dither_base::{CancelToken, Plane};
use dither_color::transfer::decode_u8;
use dither_color::{Nearest, Palette, Rgb8, Space};

use crate::Error;
use crate::font::{GLYPH_H, draw_text, text_width};

/// One colour of a product range.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MosaicColor {
    /// The maker's reference, such as `H01`.
    pub code: String,
    pub name: String,
    pub color: Rgb8,
}

/// A product range: its colours and the spacing of its pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct MosaicPalette {
    pub name: String,
    /// Centre-to-centre distance of neighbouring pieces in millimetres: 5 for midi beads, 8 for
    /// brick studs, 25.4 / count for cross-stitch fabric.
    pub pitch_mm: f32,
    pub colors: Vec<MosaicColor>,
}

/// A bead range that ships with the engine.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinMosaic {
    pub name: &'static str,
    pub description: &'static str,
    pub pitch_mm: f32,
    csv: &'static str,
}

// The bead tables are the `raw/*.csv` files of BeadColors by maxcleme and contributors,
// https://github.com/maxcleme/beadcolors at commit f97ff4283d03cef5cd7e1071a86f5892e0c0c61b,
// copied unchanged. MIT License, Copyright (c) 2020 maxcleme; the licence text is in
// `data/beadcolors/LICENSE` and must ship with the binaries. Columns: reference code, name, red,
// green, blue (sRGB), contributor. The pitches are the sizes the ranges are sold by.
pub const BUILTIN_MOSAICS: &[BuiltinMosaic] = &[
    BuiltinMosaic {
        name: "hama-midi",
        description: "Hama Midi fuse beads, 5 mm",
        pitch_mm: 5.0,
        csv: include_str!("../data/beadcolors/hama.csv"),
    },
    BuiltinMosaic {
        name: "perler",
        description: "Perler fuse beads, 5 mm",
        pitch_mm: 5.0,
        csv: include_str!("../data/beadcolors/perler.csv"),
    },
    BuiltinMosaic {
        name: "artkal-s",
        description: "Artkal S series fuse beads, 5 mm",
        pitch_mm: 5.0,
        csv: include_str!("../data/beadcolors/artkal_s.csv"),
    },
    BuiltinMosaic {
        name: "artkal-c",
        description: "Artkal C series fuse beads, 2.6 mm",
        pitch_mm: 2.6,
        csv: include_str!("../data/beadcolors/artkal_c.csv"),
    },
];

impl BuiltinMosaic {
    pub fn palette(&self) -> MosaicPalette {
        MosaicPalette::parse(self.name, self.pitch_mm, self.csv).expect("built-in tables parse")
    }
}

impl MosaicPalette {
    /// A built-in range by name.
    pub fn builtin(name: &str) -> Option<Self> {
        BUILTIN_MOSAICS
            .iter()
            .find(|b| b.name == name)
            .map(BuiltinMosaic::palette)
    }

    /// Reads a range, one colour per line, in any of these forms:
    /// `code,name,r,g,b[,…]` (as the bead tables), `code,name,#rrggbb`, `code,#rrggbb` or
    /// `#rrggbb`. Blank lines and lines starting with `//`, `;` or `# ` are comments. At most 256
    /// colours.
    pub fn parse(name: &str, pitch_mm: f32, text: &str) -> Result<Self, Error> {
        let mut colors = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with("//") || line.starts_with(';') || line.starts_with("# ") {
                continue;
            }
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let number = (colors.len() + 1).to_string();
            let rgb: Option<Vec<u8>> = fields
                .get(2..5)
                .and_then(|f| f.iter().map(|v| v.parse().ok()).collect());
            let entry = if let Some(rgb) = rgb {
                MosaicColor {
                    code: fields[0].into(),
                    name: fields[1].into(),
                    color: Rgb8::new(rgb[0], rgb[1], rgb[2]),
                }
            } else if let Some(at) = fields
                .iter()
                .position(|f| f.starts_with('#') && Rgb8::parse(f).is_some())
            {
                let color = Rgb8::parse(fields[at]).expect("checked");
                let code = if at >= 1 { fields[0].to_string() } else { number };
                let name = if at >= 2 {
                    fields[1].to_string()
                } else {
                    color.to_string()
                };
                MosaicColor { code, name, color }
            } else if let (1, Some(color)) = (fields.len(), Rgb8::parse(line)) {
                MosaicColor {
                    code: number,
                    name: color.to_string(),
                    color,
                }
            } else {
                return Err(Error::Line {
                    line: i + 1,
                    problem: format!("not a colour: {line:?}"),
                });
            };
            colors.push(entry);
        }
        if colors.is_empty() || colors.len() > dither_color::MAX_COLORS {
            return Err(Error::invalid(format!(
                "{} colours; a range has 1 to {}",
                colors.len(),
                dither_color::MAX_COLORS
            )));
        }
        Ok(Self {
            name: name.into(),
            pitch_mm,
            colors,
        })
    }

    /// A range from bare colours, numbered from 1.
    pub fn from_palette(name: &str, pitch_mm: f32, palette: &Palette) -> Self {
        let colors = palette
            .colors()
            .iter()
            .enumerate()
            .map(|(i, &color)| MosaicColor {
                code: (i + 1).to_string(),
                name: color.to_string(),
                color,
            })
            .collect();
        Self {
            name: name.into(),
            pitch_mm,
            colors,
        }
    }

    /// The colours as a palette, in order.
    pub fn palette(&self) -> Palette {
        Palette::new(self.colors.iter().map(|c| c.color).collect()).expect("1 to 256 colours")
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// Always false: a range has a colour.
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// The grid for an image of `width × height` that is `cols` pieces wide: square pieces, so the rows
/// keep the aspect ratio.
pub fn grid_size(width: u32, height: u32, cols: u32) -> (u32, u32) {
    let cols = cols.max(1);
    let rows = (f64::from(cols) * f64::from(height) / f64::from(width.max(1))).round() as u32;
    (cols, rows.max(1))
}

/// For each output index, the input indices it covers and their share.
fn box_weights(src: u32, dst: u32) -> Vec<Vec<(u32, f32)>> {
    let ratio = f64::from(src) / f64::from(dst);
    (0..dst)
        .map(|i| {
            let (a, b) = (f64::from(i) * ratio, f64::from(i + 1) * ratio);
            let span = b - a;
            (a.floor() as u32..(b.ceil() as u32).min(src))
                .filter_map(|s| {
                    let overlap = b.min(f64::from(s + 1)) - a.max(f64::from(s));
                    (overlap > 0.0).then_some((s, (overlap / span) as f32))
                })
                .collect()
        })
        .collect()
}

/// Resizes by averaging the area each output pixel covers: what a piece shows of the picture.
pub fn area_average(plane: &Plane<f32>, cols: u32, rows: u32) -> Plane<f32> {
    let (across, down) = (box_weights(plane.width(), cols), box_weights(plane.height(), rows));
    let wide = Plane::from_fn(cols, plane.height(), |x, y| {
        let row = plane.row(y);
        across[x as usize]
            .iter()
            .map(|&(s, w)| row[s as usize] * w)
            .sum::<f32>()
    });
    Plane::from_fn(cols, rows, |x, y| {
        down[y as usize].iter().map(|&(s, w)| wide.get(x, s) * w).sum::<f32>()
    })
}

/// How [`quantize`] picks colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MosaicOptions {
    /// Floyd–Steinberg error diffusion in OKLab rather than the nearest colour.
    pub dither: bool,
    /// How much error diffusion passes on, `0..=1`.
    pub strength: f32,
    /// Use at most this many colours, the ones the picture needs most; 0 for no limit.
    pub max_colors: usize,
}

impl Default for MosaicOptions {
    fn default() -> Self {
        Self {
            dither: false,
            strength: 0.8,
            max_colors: 0,
        }
    }
}

fn halftone_error(e: dither_algo_halftone::Error) -> Error {
    match e {
        dither_algo_halftone::Error::Cancelled(c) => Error::Cancelled(c),
        other => Error::invalid(other),
    }
}

/// Picks a colour of `palette` for each pixel of linear-light planes already at grid size. Indices
/// refer to the whole range.
pub fn quantize(
    rgb: [&Plane<f32>; 3],
    palette: &MosaicPalette,
    options: &MosaicOptions,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    let space = Space::Oklab;
    let (w, h) = (rgb[0].width(), rgb[0].height());
    let coords: [Plane<f32>; 3] = {
        let lab: Vec<[f32; 3]> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| space.color(rgb.map(|p| p.get(x, y).clamp(0.0, 1.0))))
            .collect();
        std::array::from_fn(|c| Plane::from_vec(w, h, lab.iter().map(|v| v[c]).collect()).expect("same size"))
    };
    let input = [&coords[0], &coords[1], &coords[2]];
    let full = palette.palette();
    let nearest = Method::Ordered {
        map: Map::Constant(32768),
        spread: Some(0.0),
    };
    let mut subset: Vec<usize> = (0..full.len()).collect();
    if options.max_colors > 0 && options.max_colors < full.len() {
        let first = dither(
            Quantize::Color {
                input,
                nearest: &Nearest::new(&full, space),
            },
            &nearest,
            [0, 0],
            cancel,
        )
        .map_err(halftone_error)?;
        let mut counts = vec![0u64; full.len()];
        for &i in first.as_slice() {
            counts[usize::from(i)] += 1;
        }
        let mut order: Vec<usize> = (0..full.len()).filter(|&i| counts[i] > 0).collect();
        order.sort_by(|&a, &b| counts[b].cmp(&counts[a]).then(a.cmp(&b)));
        order.truncate(options.max_colors);
        order.sort_unstable();
        subset = order;
    }
    let sub = Palette::new(subset.iter().map(|&i| full.colors()[i]).collect()).expect("a used colour");
    let method = if options.dither {
        let kernel = Kernel::by_name("floyd-steinberg").expect("a built-in kernel");
        let mut diffusion = Diffusion::new(kernel);
        diffusion.strength = options.strength.clamp(0.0, 1.0);
        Method::Diffusion(diffusion)
    } else {
        nearest
    };
    let indices = dither(
        Quantize::Color {
            input,
            nearest: &Nearest::new(&sub, space),
        },
        &method,
        [0, 0],
        cancel,
    )
    .map_err(halftone_error)?;
    Ok(indices.map(|i| subset[usize::from(i)] as u8))
}

/// Symbols for chart cells, without look-alikes (no 0, O, I).
const SYMBOLS: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// The chart symbol of the `k`-th colour: one character, then two.
fn symbol(k: usize) -> String {
    let n = SYMBOLS.len();
    if k < n {
        char::from(SYMBOLS[k]).to_string()
    } else {
        let k = k - n;
        format!("{}{}", char::from(SYMBOLS[(k / n) % n]), char::from(SYMBOLS[k % n]))
    }
}

/// One line of a bill of materials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomEntry {
    /// The index in the range and in the indexed result.
    pub index: u8,
    pub code: String,
    pub name: String,
    pub color: Rgb8,
    pub count: u64,
    /// The chart symbol.
    pub symbol: String,
}

/// What a mosaic takes: pieces per colour, most used first, and the finished size.
#[derive(Debug, Clone, PartialEq)]
pub struct Bom {
    pub cols: u32,
    pub rows: u32,
    pub pitch_mm: f32,
    pub entries: Vec<BomEntry>,
}

impl Bom {
    pub fn new(indices: &Plane<u8>, palette: &MosaicPalette) -> Self {
        let mut counts = vec![0u64; 256];
        for &i in indices.as_slice() {
            counts[usize::from(i)] += 1;
        }
        let mut used: Vec<usize> = (0..palette.len()).filter(|&i| counts[i] > 0).collect();
        used.sort_by(|&a, &b| counts[b].cmp(&counts[a]).then(a.cmp(&b)));
        let entries = used
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let c = &palette.colors[i];
                BomEntry {
                    index: i as u8,
                    code: c.code.clone(),
                    name: c.name.clone(),
                    color: c.color,
                    count: counts[i],
                    symbol: symbol(k),
                }
            })
            .collect();
        Self {
            cols: indices.width(),
            rows: indices.height(),
            pitch_mm: palette.pitch_mm,
            entries,
        }
    }

    /// Pieces in all.
    pub fn total(&self) -> u64 {
        self.entries.iter().map(|e| e.count).sum()
    }

    /// The finished width and height in millimetres.
    pub fn size_mm(&self) -> [f32; 2] {
        [self.cols as f32 * self.pitch_mm, self.rows as f32 * self.pitch_mm]
    }

    /// Square pegboards of `pegs` per side needed to lay it out; 0 pegs gives 0.
    pub fn boards(&self, pegs: u32) -> u32 {
        if pegs == 0 {
            return 0;
        }
        self.cols.div_ceil(pegs) * self.rows.div_ceil(pegs)
    }

    pub fn entry(&self, index: u8) -> Option<&BomEntry> {
        self.entries.iter().find(|e| e.index == index)
    }

    /// `symbol,code,name,color,count` with a header, one line per colour.
    pub fn to_csv(&self) -> String {
        let quote = |s: &str| {
            if s.contains([',', '"', '\n']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let mut out = String::from("symbol,code,name,color,count\n");
        for e in &self.entries {
            out.push_str(&format!(
                "{},{},{},{},{}\n",
                quote(&e.symbol),
                quote(&e.code),
                quote(&e.name),
                e.color,
                e.count
            ));
        }
        out
    }
}

/// How a chart looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartOptions {
    /// Pixels per piece. Symbols need at least 8.
    pub cell: u32,
    /// A dark line every this many pieces, for counting; 0 for none.
    pub major: u32,
    /// A key of symbols, codes, names and counts under the grid.
    pub legend: bool,
    /// Pegboard side for the board count in the key; 0 leaves it out.
    pub board: u32,
}

impl Default for ChartOptions {
    fn default() -> Self {
        Self {
            cell: 16,
            major: 10,
            legend: true,
            board: 29,
        }
    }
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<Rgb8>,
}

impl Canvas {
    fn fill(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, color: Rgb8) {
        let (w, h) = (i64::from(self.width), i64::from(self.height));
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                self.pixels[(y * w + x) as usize] = color;
            }
        }
    }

    fn text(&mut self, text: &str, x: i64, y: i64, scale: u32, color: Rgb8) {
        let (w, h) = (i64::from(self.width), i64::from(self.height));
        draw_text(text, x, y, scale, |px, py| {
            if (0..w).contains(&px) && (0..h).contains(&py) {
                self.pixels[(py * w + px) as usize] = color;
            }
        });
    }
}

/// Black or white, whichever reads on `color`.
fn ink_on(color: Rgb8) -> Rgb8 {
    if dither_color::luminance(color.linear()) > 0.18 {
        Rgb8::BLACK
    } else {
        Rgb8::WHITE
    }
}

/// The largest font scale at which `text` fits in a `cell` square with a pixel to spare each side.
fn symbol_scale(text: &str, cell: u32) -> u32 {
    let room = cell.saturating_sub(3);
    let width = text_width(text, 1).max(1);
    (room / width).min(room / GLYPH_H)
}

/// Draws the pattern: a grid of `indices` in the range's colours with each colour's symbol, then
/// optionally the key. Returns linear-light red, green and blue planes.
pub fn chart(indices: &Plane<u8>, palette: &MosaicPalette, bom: &Bom, options: &ChartOptions) -> [Plane<f32>; 3] {
    let cell = options.cell.clamp(2, 128);
    let (cols, rows) = (indices.width(), indices.height());
    let (grid_w, grid_h) = (cols * cell + 1, rows * cell + 1);
    let scale = (cell / 12).max(1);
    let line_h = GLYPH_H * scale + 4;
    let row_h = cell.max(line_h) + 4;
    let [mm_w, mm_h] = bom.size_mm();
    let mut header = format!("{cols} X {rows} = {}   {mm_w:.0} X {mm_h:.0} MM", bom.total());
    if options.board > 0 {
        header.push_str(&format!("   {} BOARDS OF {}", bom.boards(options.board), options.board));
    }
    let lines: Vec<String> = bom
        .entries
        .iter()
        .map(|e| format!("{}  {}  {}", e.code, e.name, e.count))
        .collect();
    let (mut width, mut height) = (grid_w, grid_h);
    if options.legend {
        let text_x = cell + 2 * scale * 3;
        let widest = lines.iter().map(|l| text_width(l, scale)).max().unwrap_or(0);
        width = width.max(text_width(&header, scale) + 2).max(text_x + widest + 2);
        height += cell / 2 + line_h + row_h * bom.entries.len() as u32 + 2;
    }
    let mut canvas = Canvas {
        width,
        height,
        pixels: vec![Rgb8::WHITE; (width * height) as usize],
    };
    let cell_i = i64::from(cell);
    let draw_cell = |canvas: &mut Canvas, x: i64, y: i64, color: Rgb8, symbol: &str| {
        canvas.fill(x, y, x + cell_i, y + cell_i, color);
        let s = symbol_scale(symbol, cell);
        if s > 0 {
            let (tw, th) = (i64::from(text_width(symbol, s)), i64::from(GLYPH_H * s));
            canvas.text(
                symbol,
                x + 1 + (cell_i - 1 - tw) / 2,
                y + 1 + (cell_i - 1 - th) / 2,
                s,
                ink_on(color),
            );
        }
    };
    for y in 0..rows {
        for x in 0..cols {
            let index = indices.get(x, y);
            let color = palette.colors.get(usize::from(index)).map_or(Rgb8::WHITE, |c| c.color);
            let symbol = bom.entry(index).map_or("", |e| e.symbol.as_str());
            draw_cell(&mut canvas, i64::from(x * cell), i64::from(y * cell), color, symbol);
        }
    }
    let (minor, major) = (Rgb8::new(150, 150, 150), Rgb8::new(32, 32, 32));
    for (count, horizontal) in [(cols, false), (rows, true)] {
        for i in 0..=count {
            let color = if options.major > 0 && (i % options.major == 0 || i == count) {
                major
            } else {
                minor
            };
            let at = i64::from(i * cell);
            if horizontal {
                canvas.fill(0, at, i64::from(grid_w), at + 1, color);
            } else {
                canvas.fill(at, 0, at + 1, i64::from(grid_h), color);
            }
        }
    }
    if options.legend {
        let mut y = i64::from(grid_h + cell / 2);
        canvas.text(&header, 1, y + 2, scale, Rgb8::BLACK);
        y += i64::from(line_h);
        let text_x = i64::from(cell + 2 * scale * 3);
        for (entry, line) in bom.entries.iter().zip(&lines) {
            draw_cell(&mut canvas, 1, y + 2, entry.color, &entry.symbol);
            canvas.fill(1, y + 2, i64::from(cell) + 1, y + 3, minor);
            let text_y = y + 2 + (i64::from(cell) - i64::from(GLYPH_H * scale)) / 2;
            canvas.text(line, text_x, text_y, scale, Rgb8::BLACK);
            y += i64::from(row_h);
        }
    }
    let Canvas { width, height, pixels } = canvas;
    let channel = |pick: fn(&Rgb8) -> u8| {
        Plane::from_vec(width, height, pixels.iter().map(|p| decode_u8(pick(p))).collect()).expect("canvas size")
    };
    [channel(|p| p.r), channel(|p| p.g), channel(|p| p.b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_parse_with_codes_and_names() {
        for b in BUILTIN_MOSAICS {
            let p = b.palette();
            assert!(p.len() > 50, "{}", b.name);
            assert!(p.colors.iter().all(|c| !c.code.is_empty() && !c.name.is_empty()));
        }
        let hama = MosaicPalette::builtin("hama-midi").unwrap();
        assert_eq!(hama.colors[0].code, "H01");
        assert_eq!(hama.colors[0].color, Rgb8::new(229, 236, 241));
    }

    #[test]
    fn parses_the_short_forms() {
        let p = MosaicPalette::parse("x", 8.0, "// bricks\n21,Bright Red,#c91a09\n24,#f2cd37\n#000000\n\n").unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(
            (p.colors[0].code.as_str(), p.colors[0].name.as_str()),
            ("21", "Bright Red")
        );
        assert_eq!(p.colors[1].code, "24");
        assert_eq!(p.colors[2].code, "3");
        assert!(matches!(
            MosaicPalette::parse("x", 5.0, "red\n"),
            Err(Error::Line { line: 1, .. })
        ));
    }

    #[test]
    fn symbols_are_distinct() {
        let all: Vec<String> = (0..300).map(symbol).collect();
        for (i, s) in all.iter().enumerate() {
            assert!(!all[..i].contains(s), "{s}");
        }
    }

    #[test]
    fn area_average_keeps_the_mean() {
        let plane = Plane::from_fn(10, 7, |x, y| (x * 7 + y) as f32 / 70.0);
        let small = area_average(&plane, 3, 2);
        let mean = |p: &Plane<f32>| p.as_slice().iter().sum::<f32>() / p.len() as f32;
        assert!((mean(&plane) - mean(&small)).abs() < 1e-4);
    }
}
