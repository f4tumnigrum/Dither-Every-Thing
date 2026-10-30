//! Characters drawn from their definition rather than from a font: block elements, quadrants,
//! sextants, octants, separated mosaics, legacy-computing eighths, shades, braille, box drawing and
//! a few geometric symbols of code page 437.
//!
//! Mosaics are exact: a sub-block covers exactly its share of the cell, so the coverage the matcher
//! sees is what any correct font draws. Box drawing and dots snap to whole pixels the way terminal
//! fonts do, so lines stay crisp at small cell sizes.

use crate::mosaic;
use crate::raster::Outline;

/// A pixel pattern for shade characters, independent of where the cell sits in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Solid,
    /// One pixel in four, ░.
    Light,
    /// A checkerboard, ▒.
    Medium,
    /// The other checkerboard.
    InverseMedium,
    /// Three pixels in four, ▓.
    Dark,
}

impl Fill {
    fn at(self, x: usize, y: usize) -> f32 {
        let on = match self {
            Self::Solid => true,
            Self::Light => x % 4 == 2 * (y % 2),
            Self::Medium => (x + y).is_multiple_of(2),
            Self::InverseMedium => (x + y) % 2 == 1,
            Self::Dark => x % 4 != 2 * (y % 2),
        };
        if on { 1.0 } else { 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Layer {
    /// Adds the outline's area, patterned by the fill.
    Add(Outline, Fill),
    /// Removes the outline's area from what came before.
    Cut(Outline),
}

/// A procedural glyph at one cell size, as layers applied in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    layers: Vec<Layer>,
}

impl Shape {
    fn solid(outline: Outline) -> Self {
        Self {
            layers: vec![Layer::Add(outline, Fill::Solid)],
        }
    }

    fn add(&mut self, outline: Outline, fill: Fill) {
        self.layers.push(Layer::Add(outline, fill));
    }

    fn cut(&mut self, outline: Outline) {
        self.layers.push(Layer::Cut(outline));
    }

    /// Coverage of a `width × height` cell, row by row.
    pub fn coverage(&self, width: u32, height: u32) -> Vec<f32> {
        let (w, h) = (width as usize, height as usize);
        let mut out = vec![0.0f32; w * h];
        for layer in &self.layers {
            match layer {
                Layer::Add(outline, fill) => {
                    let c = outline.rasterize(width, height);
                    for (i, (o, c)) in out.iter_mut().zip(c).enumerate() {
                        *o = o.max(c * fill.at(i % w, i / w));
                    }
                }
                Layer::Cut(outline) => {
                    let c = outline.rasterize(width, height);
                    for (o, c) in out.iter_mut().zip(c) {
                        *o *= 1.0 - c;
                    }
                }
            }
        }
        out
    }

    /// An outline that draws the shape: the solid outline itself when the shape is only solid
    /// areas, else runs of the pixels at least half covered.
    pub fn outline(&self, width: u32, height: u32) -> Outline {
        if let [Layer::Add(outline, Fill::Solid)] = self.layers.as_slice() {
            return outline.clone();
        }
        let coverage = self.coverage(width, height);
        let mut out = Outline::new();
        let w = width as usize;
        for (y, row) in coverage.chunks_exact(w.max(1)).enumerate() {
            let mut x = 0;
            while x < w {
                if row[x] >= 0.5 {
                    let start = x;
                    while x < w && row[x] >= 0.5 {
                        x += 1;
                    }
                    out.rect(start as f32, y as f32, x as f32, y as f32 + 1.0);
                } else {
                    x += 1;
                }
            }
        }
        out
    }
}

/// Whether [`shape`] draws `c`.
pub fn has(c: char) -> bool {
    shape(c, 8, 16).is_some()
}

/// The shape of `c` in a `width × height` cell, if it is drawn procedurally.
pub fn shape(c: char, width: u32, height: u32) -> Option<Shape> {
    let (w, h) = (width as f32, height as f32);
    let cp = c as u32;
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let mut o = Outline::new();
        o.rect(x0 * w, y0 * h, x1 * w, y1 * h);
        o
    };
    if let Some((cols, rows, bits, separated)) = mosaic::pattern(c) {
        return Some(Shape::solid(blocks(cols, rows, bits, separated, w, h)));
    }
    if let Some(bits) = mosaic::octant_bits(c).filter(|_| c != ' ') {
        return Some(Shape::solid(blocks(2, 4, bits, false, w, h)));
    }
    if let Some(bits) = mosaic::braille_bits(c) {
        return Some(Shape::solid(braille(bits, w, h)));
    }
    if (0x2500..=0x257f).contains(&cp) {
        return Some(box_drawing(cp, width, height));
    }
    let eighth = |k: u32| k as f32 / 8.0;
    let shape = match cp {
        0x20 | 0xa0 | 0x3000 => Shape::solid(Outline::new()),
        0x2580 => Shape::solid(rect(0.0, 0.0, 1.0, 0.5)),
        0x2581..=0x2588 => Shape::solid(rect(0.0, 1.0 - eighth(cp - 0x2580), 1.0, 1.0)),
        0x2589..=0x258f => Shape::solid(rect(0.0, 0.0, eighth(8 - (cp - 0x2588)), 1.0)),
        0x2590 => Shape::solid(rect(0.5, 0.0, 1.0, 1.0)),
        0x2591 => patterned(rect(0.0, 0.0, 1.0, 1.0), Fill::Light),
        0x2592 => patterned(rect(0.0, 0.0, 1.0, 1.0), Fill::Medium),
        0x2593 => patterned(rect(0.0, 0.0, 1.0, 1.0), Fill::Dark),
        0x2594 => Shape::solid(rect(0.0, 0.0, 1.0, 0.125)),
        0x2595 => Shape::solid(rect(0.875, 0.0, 1.0, 1.0)),
        // VERTICAL ONE EIGHTH BLOCK-2 … -7, HORIZONTAL ONE EIGHTH BLOCK-2 … -7.
        0x1fb70..=0x1fb75 => {
            let k = cp - 0x1fb70 + 1;
            Shape::solid(rect(eighth(k), 0.0, eighth(k + 1), 1.0))
        }
        0x1fb76..=0x1fb7b => {
            let k = cp - 0x1fb76 + 1;
            Shape::solid(rect(0.0, eighth(k), 1.0, eighth(k + 1)))
        }
        0x1fb7c..=0x1fb80 => {
            let (left, right, up, down) = match cp {
                0x1fb7c => (true, false, false, true),
                0x1fb7d => (true, false, true, false),
                0x1fb7e => (false, true, true, false),
                0x1fb7f => (false, true, false, true),
                _ => (false, false, true, true),
            };
            let mut o = Outline::new();
            if left {
                o.rect(0.0, 0.0, w / 8.0, h);
            }
            if right {
                o.rect(w * 7.0 / 8.0, 0.0, w, h);
            }
            if up {
                o.rect(0.0, 0.0, w, h / 8.0);
            }
            if down {
                o.rect(0.0, h * 7.0 / 8.0, w, h);
            }
            Shape::solid(o)
        }
        0x1fb81 => {
            let mut o = Outline::new();
            for k in [0, 2, 4, 7] {
                o.rect(0.0, h * eighth(k), w, h * eighth(k + 1));
            }
            Shape::solid(o)
        }
        // UPPER ONE QUARTER … SEVEN EIGHTHS, RIGHT ONE QUARTER … SEVEN EIGHTHS.
        0x1fb82..=0x1fb86 => Shape::solid(rect(0.0, 0.0, 1.0, eighth([2, 3, 5, 6, 7][(cp - 0x1fb82) as usize]))),
        0x1fb87..=0x1fb8b => Shape::solid(rect(
            1.0 - eighth([2, 3, 5, 6, 7][(cp - 0x1fb87) as usize]),
            0.0,
            1.0,
            1.0,
        )),
        0x1fb8c => patterned(rect(0.0, 0.0, 0.5, 1.0), Fill::Medium),
        0x1fb8d => patterned(rect(0.5, 0.0, 1.0, 1.0), Fill::Medium),
        0x1fb8e => patterned(rect(0.0, 0.0, 1.0, 0.5), Fill::Medium),
        0x1fb8f => patterned(rect(0.0, 0.5, 1.0, 1.0), Fill::Medium),
        0x1fb90 => patterned(rect(0.0, 0.0, 1.0, 1.0), Fill::InverseMedium),
        0x1fb91 => {
            let mut s = Shape::solid(rect(0.0, 0.0, 1.0, 0.5));
            s.add(rect(0.0, 0.5, 1.0, 1.0), Fill::InverseMedium);
            s
        }
        0x1fb92 => {
            let mut s = Shape::solid(rect(0.0, 0.5, 1.0, 1.0));
            s.add(rect(0.0, 0.0, 1.0, 0.5), Fill::InverseMedium);
            s
        }
        0x1fb94 => {
            let mut s = Shape::solid(rect(0.5, 0.0, 1.0, 1.0));
            s.add(rect(0.0, 0.0, 0.5, 1.0), Fill::InverseMedium);
            s
        }
        0x1fb95 | 0x1fb96 => {
            // A checkerboard of 2 × 4 squares, which look square in a 1:2 cell.
            let mut o = Outline::new();
            for row in 0..4u32 {
                for col in 0..2u32 {
                    if (row + col) % 2 == u32::from(cp == 0x1fb96) {
                        o.rect(
                            w * col as f32 / 2.0,
                            h * row as f32 / 4.0,
                            w * (col + 1) as f32 / 2.0,
                            h * (row + 1) as f32 / 4.0,
                        );
                    }
                }
            }
            Shape::solid(o)
        }
        0x1fbe4 => Shape::solid(rect(0.25, 0.0, 0.75, 0.5)),
        0x1fbe5 => Shape::solid(rect(0.25, 0.5, 0.75, 1.0)),
        0x1fbe6 => Shape::solid(rect(0.0, 0.25, 0.5, 0.75)),
        0x1fbe7 => Shape::solid(rect(0.5, 0.25, 1.0, 0.75)),
        // Unicode 16's quarter-block pieces, named "<part> OF <quarter> BLOCK".
        0x1cea0..=0x1ceaf => {
            let [x0, y0, x1, y1] = [
                [0.5, 0.75, 1.0, 1.0],
                [0.25, 0.75, 1.0, 1.0],
                [0.0, 0.75, 0.75, 1.0],
                [0.0, 0.75, 0.5, 1.0],
                [0.0, 0.5, 0.25, 1.0],
                [0.0, 0.25, 0.25, 1.0],
                [0.0, 0.0, 0.25, 0.75],
                [0.0, 0.0, 0.25, 0.5],
                [0.0, 0.0, 0.5, 0.25],
                [0.0, 0.0, 0.75, 0.25],
                [0.25, 0.0, 1.0, 0.25],
                [0.5, 0.0, 1.0, 0.25],
                [0.75, 0.0, 1.0, 0.5],
                [0.75, 0.0, 1.0, 0.75],
                [0.75, 0.25, 1.0, 1.0],
                [0.75, 0.5, 1.0, 1.0],
            ][(cp - 0x1cea0) as usize];
            Shape::solid(rect(x0, y0, x1, y1))
        }
        // Triangles: ◢ ◣ ◤ ◥.
        0x25e2..=0x25e5 => {
            let points = match cp {
                0x25e2 => [[w, 0.0], [w, h], [0.0, h]],
                0x25e3 => [[0.0, 0.0], [w, h], [0.0, h]],
                0x25e4 => [[0.0, 0.0], [w, 0.0], [0.0, h]],
                _ => [[0.0, 0.0], [w, 0.0], [w, h]],
            };
            let mut o = Outline::new();
            o.polygon(&points);
            Shape::solid(o)
        }
        0x25a0 => {
            let side = (w * 0.5).round();
            let (x0, y0) = (((w - side) / 2.0).floor(), ((h - side) / 2.0).floor());
            let mut o = Outline::new();
            o.rect(x0, y0, x0 + side, y0 + side);
            Shape::solid(o)
        }
        0x25ac => Shape::solid(rect(0.0, 0.5625, 1.0, 0.75)),
        0x25b2 | 0x25bc | 0x25ba | 0x25c4 => {
            let p = |x: f32, y: f32| [x * w, y * h];
            let points = match cp {
                0x25b2 => [p(0.5, 0.25), p(0.95, 0.75), p(0.05, 0.75)],
                0x25bc => [p(0.05, 0.25), p(0.95, 0.25), p(0.5, 0.75)],
                0x25ba => [p(0.05, 0.2), p(0.95, 0.5), p(0.05, 0.8)],
                _ => [p(0.95, 0.2), p(0.95, 0.8), p(0.05, 0.5)],
            };
            let mut o = Outline::new();
            o.polygon(&points);
            Shape::solid(o)
        }
        0x2022 | 0x25cf | 0x2219 | 0x25d8 | 0x25cb | 0x25d9 => {
            let r = match cp {
                0x2022 | 0x25d8 => 0.25 * w,
                0x2219 => 0.125 * w,
                _ => 0.4 * w,
            };
            let centre = [w / 2.0, h / 2.0];
            let ring = (w / 8.0).round().max(1.0);
            let mut disc = Outline::new();
            disc.ellipse(centre, [r, r], 48, true);
            match cp {
                0x25d8 => {
                    let mut s = Shape::solid(rect(0.0, 0.0, 1.0, 1.0));
                    s.cut(disc);
                    s
                }
                0x25cb | 0x25d9 => {
                    let mut ring_outline = disc;
                    ring_outline.ellipse(centre, [r - ring, r - ring], 48, false);
                    if cp == 0x25cb {
                        Shape::solid(ring_outline)
                    } else {
                        let mut s = Shape::solid(rect(0.0, 0.0, 1.0, 1.0));
                        s.cut(ring_outline);
                        s
                    }
                }
                _ => Shape::solid(disc),
            }
        }
        _ => return None,
    };
    Some(shape)
}

fn patterned(outline: Outline, fill: Fill) -> Shape {
    Shape {
        layers: vec![Layer::Add(outline, fill)],
    }
}

/// Sub-blocks of a `cols × rows` mosaic; separated mosaics leave a gap around each block, as
/// teletext draws them.
fn blocks(cols: u32, rows: u32, bits: u8, separated: bool, w: f32, h: f32) -> Outline {
    let mut o = Outline::new();
    let (bw, bh) = (w / cols as f32, h / rows as f32);
    let on = |c: u32, r: u32| bits >> (r * cols + c) & 1 == 1;
    if separated {
        let (gx, gy) = (bw / 6.0, bh / 6.0);
        for r in 0..rows {
            for c in (0..cols).filter(|&c| on(c, r)) {
                let (x, y) = (c as f32 * bw, r as f32 * bh);
                o.rect(x + gx, y + gy, x + bw - gx, y + bh - gy);
            }
        }
        return o;
    }
    // Runs along rows, then rows with the same runs stacked, so a full block is one rectangle.
    let runs = |r: u32| -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let mut c = 0;
        while c < cols {
            if on(c, r) {
                let start = c;
                while c < cols && on(c, r) {
                    c += 1;
                }
                out.push((start, c));
            } else {
                c += 1;
            }
        }
        out
    };
    let mut r = 0;
    while r < rows {
        let here = runs(r);
        let mut end = r + 1;
        while end < rows && runs(end) == here {
            end += 1;
        }
        for (c0, c1) in here {
            o.rect(c0 as f32 * bw, r as f32 * bh, c1 as f32 * bw, end as f32 * bh);
        }
        r = end;
    }
    o
}

fn braille(bits: u8, w: f32, h: f32) -> Outline {
    let mut o = Outline::new();
    let r = 0.32 * (w / 2.0).min(h / 4.0);
    for col in 0..2 {
        for row in 0..4 {
            if bits & mosaic::braille_bit(col, row) != 0 {
                let centre = [w * (2 * col + 1) as f32 / 4.0, h * (2 * row + 1) as f32 / 8.0];
                o.ellipse(centre, [r, r], 24, true);
            }
        }
    }
    o
}

/// Line weights of each box-drawing character U+2500–257F: up, right, down, left as 0 none,
/// 1 light, 2 heavy, 3 double; then the dash count, 1 for arcs, and 1 ╱, 2 ╲, 3 ╳. Derived from
/// the character names in the Unicode Character Database.
const BOX: [[u8; 7]; 128] = [
    [0, 1, 0, 1, 0, 0, 0],
    [0, 2, 0, 2, 0, 0, 0],
    [1, 0, 1, 0, 0, 0, 0],
    [2, 0, 2, 0, 0, 0, 0],
    [0, 1, 0, 1, 3, 0, 0],
    [0, 2, 0, 2, 3, 0, 0],
    [1, 0, 1, 0, 3, 0, 0],
    [2, 0, 2, 0, 3, 0, 0],
    [0, 1, 0, 1, 4, 0, 0],
    [0, 2, 0, 2, 4, 0, 0],
    [1, 0, 1, 0, 4, 0, 0],
    [2, 0, 2, 0, 4, 0, 0],
    [0, 1, 1, 0, 0, 0, 0],
    [0, 2, 1, 0, 0, 0, 0],
    [0, 1, 2, 0, 0, 0, 0],
    [0, 2, 2, 0, 0, 0, 0],
    [0, 0, 1, 1, 0, 0, 0],
    [0, 0, 1, 2, 0, 0, 0],
    [0, 0, 2, 1, 0, 0, 0],
    [0, 0, 2, 2, 0, 0, 0],
    [1, 1, 0, 0, 0, 0, 0],
    [1, 2, 0, 0, 0, 0, 0],
    [2, 1, 0, 0, 0, 0, 0],
    [2, 2, 0, 0, 0, 0, 0],
    [1, 0, 0, 1, 0, 0, 0],
    [1, 0, 0, 2, 0, 0, 0],
    [2, 0, 0, 1, 0, 0, 0],
    [2, 0, 0, 2, 0, 0, 0],
    [1, 1, 1, 0, 0, 0, 0],
    [1, 2, 1, 0, 0, 0, 0],
    [2, 1, 1, 0, 0, 0, 0],
    [1, 1, 2, 0, 0, 0, 0],
    [2, 1, 2, 0, 0, 0, 0],
    [2, 2, 1, 0, 0, 0, 0],
    [1, 2, 2, 0, 0, 0, 0],
    [2, 2, 2, 0, 0, 0, 0],
    [1, 0, 1, 1, 0, 0, 0],
    [1, 0, 1, 2, 0, 0, 0],
    [2, 0, 1, 1, 0, 0, 0],
    [1, 0, 2, 1, 0, 0, 0],
    [2, 0, 2, 1, 0, 0, 0],
    [2, 0, 1, 2, 0, 0, 0],
    [1, 0, 2, 2, 0, 0, 0],
    [2, 0, 2, 2, 0, 0, 0],
    [0, 1, 1, 1, 0, 0, 0],
    [0, 1, 1, 2, 0, 0, 0],
    [0, 2, 1, 1, 0, 0, 0],
    [0, 2, 1, 2, 0, 0, 0],
    [0, 1, 2, 1, 0, 0, 0],
    [0, 1, 2, 2, 0, 0, 0],
    [0, 2, 2, 1, 0, 0, 0],
    [0, 2, 2, 2, 0, 0, 0],
    [1, 1, 0, 1, 0, 0, 0],
    [1, 1, 0, 2, 0, 0, 0],
    [1, 2, 0, 1, 0, 0, 0],
    [1, 2, 0, 2, 0, 0, 0],
    [2, 1, 0, 1, 0, 0, 0],
    [2, 1, 0, 2, 0, 0, 0],
    [2, 2, 0, 1, 0, 0, 0],
    [2, 2, 0, 2, 0, 0, 0],
    [1, 1, 1, 1, 0, 0, 0],
    [1, 1, 1, 2, 0, 0, 0],
    [1, 2, 1, 1, 0, 0, 0],
    [1, 2, 1, 2, 0, 0, 0],
    [2, 1, 1, 1, 0, 0, 0],
    [1, 1, 2, 1, 0, 0, 0],
    [2, 1, 2, 1, 0, 0, 0],
    [2, 1, 1, 2, 0, 0, 0],
    [2, 2, 1, 1, 0, 0, 0],
    [1, 1, 2, 2, 0, 0, 0],
    [1, 2, 2, 1, 0, 0, 0],
    [2, 2, 1, 2, 0, 0, 0],
    [1, 2, 2, 2, 0, 0, 0],
    [2, 1, 2, 2, 0, 0, 0],
    [2, 2, 2, 1, 0, 0, 0],
    [2, 2, 2, 2, 0, 0, 0],
    [0, 1, 0, 1, 2, 0, 0],
    [0, 2, 0, 2, 2, 0, 0],
    [1, 0, 1, 0, 2, 0, 0],
    [2, 0, 2, 0, 2, 0, 0],
    [0, 3, 0, 3, 0, 0, 0],
    [3, 0, 3, 0, 0, 0, 0],
    [0, 3, 1, 0, 0, 0, 0],
    [0, 1, 3, 0, 0, 0, 0],
    [0, 3, 3, 0, 0, 0, 0],
    [0, 0, 1, 3, 0, 0, 0],
    [0, 0, 3, 1, 0, 0, 0],
    [0, 0, 3, 3, 0, 0, 0],
    [1, 3, 0, 0, 0, 0, 0],
    [3, 1, 0, 0, 0, 0, 0],
    [3, 3, 0, 0, 0, 0, 0],
    [1, 0, 0, 3, 0, 0, 0],
    [3, 0, 0, 1, 0, 0, 0],
    [3, 0, 0, 3, 0, 0, 0],
    [1, 3, 1, 0, 0, 0, 0],
    [3, 1, 3, 0, 0, 0, 0],
    [3, 3, 3, 0, 0, 0, 0],
    [1, 0, 1, 3, 0, 0, 0],
    [3, 0, 3, 1, 0, 0, 0],
    [3, 0, 3, 3, 0, 0, 0],
    [0, 3, 1, 3, 0, 0, 0],
    [0, 1, 3, 1, 0, 0, 0],
    [0, 3, 3, 3, 0, 0, 0],
    [1, 3, 0, 3, 0, 0, 0],
    [3, 1, 0, 1, 0, 0, 0],
    [3, 3, 0, 3, 0, 0, 0],
    [1, 3, 1, 3, 0, 0, 0],
    [3, 1, 3, 1, 0, 0, 0],
    [3, 3, 3, 3, 0, 0, 0],
    [0, 1, 1, 0, 0, 1, 0],
    [0, 0, 1, 1, 0, 1, 0],
    [1, 0, 0, 1, 0, 1, 0],
    [1, 1, 0, 0, 0, 1, 0],
    [0, 0, 0, 0, 0, 0, 1],
    [0, 0, 0, 0, 0, 0, 2],
    [0, 0, 0, 0, 0, 0, 3],
    [0, 0, 0, 1, 0, 0, 0],
    [1, 0, 0, 0, 0, 0, 0],
    [0, 1, 0, 0, 0, 0, 0],
    [0, 0, 1, 0, 0, 0, 0],
    [0, 0, 0, 2, 0, 0, 0],
    [2, 0, 0, 0, 0, 0, 0],
    [0, 2, 0, 0, 0, 0, 0],
    [0, 0, 2, 0, 0, 0, 0],
    [0, 2, 0, 1, 0, 0, 0],
    [1, 0, 2, 0, 0, 0, 0],
    [0, 1, 0, 2, 0, 0, 0],
    [2, 0, 1, 0, 0, 0, 0],
];

/// Box drawing: arms from the centre out, double lines as a band with its middle cut out, so joins
/// come out as terminal fonts draw them (╔ has an inner and an outer corner).
fn box_drawing(cp: u32, width: u32, height: u32) -> Shape {
    let [up, right, down, left, dashes, arc, diagonal] = BOX[(cp - 0x2500) as usize];
    let (w, h) = (width as f32, height as f32);
    let t = (width.min(height) as f32 / 8.0).round().max(1.0);
    let thickness = |weight: u8| match weight {
        1 => t,
        2 => 2.0 * t,
        3 => 3.0 * t,
        _ => 0.0,
    };
    // Where a line of thickness `k` starts across an axis of length `len`, on whole pixels.
    let start = |len: f32, k: f32| ((len - k) / 2.0).floor();

    if diagonal != 0 {
        let mut o = Outline::new();
        let half = t / 2.0;
        let length = (w * w + h * h).sqrt();
        let (nx, ny) = (h / length * half, w / length * half);
        // Both strokes wound the same way, so where ╳ crosses they add rather than cancel.
        if diagonal & 1 != 0 {
            o.polygon(&[[w + nx, ny], [w - nx, -ny], [-nx, h - ny], [nx, h + ny]]);
        }
        if diagonal & 2 != 0 {
            o.polygon(&[[w - nx, h + ny], [w + nx, h - ny], [nx, -ny], [-nx, ny]]);
        }
        return Shape::solid(o);
    }

    let vertical = up.max(down);
    let horizontal = left.max(right);
    let kv = thickness(vertical);
    let kh = thickness(horizontal);
    // Arms reach past the centre to the far side of the widest line across them.
    let (vx, hy) = (start(w, kv.max(t)), start(h, kh.max(t)));

    if arc != 0 {
        let r = (w / 2.0).min(h / 2.0);
        let (cx, cy) = (start(w, t) + t / 2.0, start(h, t) + t / 2.0);
        let (sx, sy) = (if right != 0 { 1.0 } else { -1.0 }, if down != 0 { 1.0 } else { -1.0 });
        let centre = [cx + sx * r, cy + sy * r];
        let mut o = Outline::new();
        let quarter = |radius: f32| -> Vec<[f32; 2]> {
            (0..=16)
                .map(|i| {
                    let a = std::f32::consts::FRAC_PI_2 * i as f32 / 16.0;
                    [
                        centre[0] - sx * radius * libm::cosf(a),
                        centre[1] - sy * radius * libm::sinf(a),
                    ]
                })
                .collect()
        };
        let mut ring = quarter(r + t / 2.0);
        ring.extend(quarter(r - t / 2.0).into_iter().rev());
        o.polygon(&ring);
        // Straight on from the arc's ends to the cell edges.
        let (x0, x1) = if sx > 0.0 { (centre[0], w) } else { (0.0, centre[0]) };
        o.rect(x0, cy - t / 2.0, x1, cy + t / 2.0);
        let (y0, y1) = if sy > 0.0 { (centre[1], h) } else { (0.0, centre[1]) };
        o.rect(cx - t / 2.0, y0, cx + t / 2.0, y1);
        return Shape::solid(o);
    }

    let mut bands = Outline::new();
    let mut gaps = Outline::new();
    let mut lines = Outline::new();
    let double_v = vertical == 3;
    let double_h = horizontal == 3;
    let dash = |o: &mut Outline, along_x: bool, a0: f32, a1: f32, b0: f32, b1: f32| {
        if dashes == 0 {
            if along_x {
                o.rect(a0, b0, a1, b1);
            } else {
                o.rect(b0, a0, b1, a1);
            }
            return;
        }
        let len = if along_x { w } else { h };
        let slot = len / f32::from(dashes);
        let gap = (slot / 3.0).round().max(1.0);
        for i in 0..dashes {
            let s0 = (slot * f32::from(i) + gap / 2.0).round();
            let s1 = (slot * f32::from(i + 1) - gap / 2.0).round().max(s0 + 1.0);
            if along_x {
                o.rect(s0, b0, s1, b1);
            } else {
                o.rect(b0, s0, b1, s1);
            }
        }
    };
    // Horizontal arms.
    for (weight, is_left) in [(left, true), (right, false)] {
        if weight == 0 {
            continue;
        }
        let k = thickness(weight);
        let y0 = start(h, k);
        let (x0, x1) = if is_left { (0.0, vx + kv.max(t)) } else { (vx, w) };
        if dashes != 0 && left == right {
            // Dashed lines run the whole width once.
            if is_left {
                dash(&mut lines, true, 0.0, w, y0, y0 + k);
            }
            continue;
        }
        if weight == 3 {
            bands.rect(x0, y0, x1, y0 + k);
            let (g0, g1) = if is_left {
                (0.0, if double_v { start(w, 3.0 * t) + 2.0 * t } else { x1 })
            } else {
                (if double_v { start(w, 3.0 * t) + t } else { x0 }, w)
            };
            gaps.rect(g0, y0 + t, g1, y0 + 2.0 * t);
        } else {
            lines.rect(x0, y0, x1, y0 + k);
        }
    }
    // Vertical arms.
    for (weight, is_up) in [(up, true), (down, false)] {
        if weight == 0 {
            continue;
        }
        let k = thickness(weight);
        let x0 = start(w, k);
        let (y0, y1) = if is_up { (0.0, hy + kh.max(t)) } else { (hy, h) };
        if dashes != 0 && up == down {
            if is_up {
                dash(&mut lines, false, 0.0, h, x0, x0 + k);
            }
            continue;
        }
        if weight == 3 {
            bands.rect(x0, y0, x0 + k, y1);
            let (g0, g1) = if is_up {
                (0.0, if double_h { start(h, 3.0 * t) + 2.0 * t } else { y1 })
            } else {
                (if double_h { start(h, 3.0 * t) + t } else { y0 }, h)
            };
            gaps.rect(x0 + t, g0, x0 + 2.0 * t, g1);
        } else {
            lines.rect(x0, y0, x0 + k, y1);
        }
    }
    let mut shape = Shape::default();
    if !bands.is_empty() {
        shape.add(bands, Fill::Solid);
        shape.cut(gaps);
    }
    shape.add(lines, Fill::Solid);
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits_at(c: char, cols: u32, rows: u32) -> u32 {
        let (w, h) = (cols * 4, rows * 4);
        let cov = shape(c, w, h).unwrap().coverage(w, h);
        let mut bits = 0;
        for i in 0..cols * rows {
            let (x, y) = ((i % cols) * 4 + 2, (i / cols) * 4 + 2);
            if cov[(y * w + x) as usize] > 0.5 {
                bits |= 1 << i;
            }
        }
        bits
    }

    #[test]
    fn every_octant_draws_its_pattern() {
        for bits in 0..=255u32 {
            assert_eq!(bits_at(mosaic::octant(bits as u8), 2, 4), bits, "{bits}");
        }
    }

    #[test]
    fn every_sextant_and_quadrant_draws_its_pattern() {
        for bits in 0..64u32 {
            assert_eq!(bits_at(mosaic::sextant(bits as u8), 2, 3), bits);
        }
        for (bits, &c) in mosaic::QUADRANTS.iter().enumerate() {
            assert_eq!(bits_at(c, 2, 2), bits as u32);
        }
    }

    #[test]
    fn mosaics_cover_their_exact_share() {
        // 8×16 cells split sextant rows at 5⅓ pixels, so coverage is fractional there.
        let cov = shape(mosaic::sextant(1), 8, 16).unwrap().coverage(8, 16);
        let total: f32 = cov.iter().sum();
        assert!((total - 128.0 / 6.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn shades_have_their_density() {
        for (c, density) in [('░', 0.25), ('▒', 0.5), ('▓', 0.75)] {
            let cov = shape(c, 8, 16).unwrap().coverage(8, 16);
            let mean = cov.iter().sum::<f32>() / 128.0;
            assert!((mean - density).abs() < 1e-6, "{c} {mean}");
        }
    }

    #[test]
    fn double_corners_have_two_lines() {
        // ╔ at 8×16: a column through x = 3..6 holds two vertical lines below the corner.
        let cov = shape('╔', 8, 16).unwrap().coverage(8, 16);
        let row: Vec<u8> = (0..8).map(|x| u8::from(cov[14 * 8 + x] > 0.5)).collect();
        assert_eq!(row, [0, 0, 1, 0, 1, 0, 0, 0]);
        let across: Vec<u8> = (0..8).map(|y| u8::from(cov[y * 8 + 7] > 0.5)).collect();
        assert_eq!(&across[6..8], &[1, 0]);
        let light = shape('─', 8, 16).unwrap().coverage(8, 16);
        assert_eq!(light.iter().sum::<f32>(), 8.0);
    }
}
