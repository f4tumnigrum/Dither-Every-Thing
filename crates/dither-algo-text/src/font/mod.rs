//! Fonts the atlas draws from: TrueType/OpenType outlines, BDF and PSF bitmaps, and the built-in
//! public-domain 8×8 font.
//!
//! A font gives a cell size (the advance of a half-width character and the line height) at a size,
//! and per character either an outline or a bitmap placed in that cell.

mod bdf;
mod font8x8;
mod psf;
mod ttf;

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

pub use ttf::OutlineFont;

use crate::Error;
use crate::raster::Outline;

/// A glyph of a bitmap font, already placed in its cell: `width × height` pixels, one byte each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapGlyph {
    pub width: u32,
    pub pixels: Vec<u8>,
}

/// A bitmap font with one cell size. Bitmaps scale by whole numbers only, without smoothing, so
/// retro fonts keep their pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapFont {
    pub name: String,
    /// The advance of a half-width character.
    pub width: u32,
    /// The line height.
    pub height: u32,
    glyphs: BTreeMap<char, BitmapGlyph>,
}

impl BitmapFont {
    pub(crate) fn new(name: String, width: u32, height: u32, glyphs: BTreeMap<char, BitmapGlyph>) -> Self {
        Self {
            name,
            width,
            height,
            glyphs,
        }
    }

    pub fn glyph(&self, c: char) -> Option<&BitmapGlyph> {
        self.glyphs.get(&c)
    }

    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.glyphs.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

static BUILTIN: LazyLock<Arc<BitmapFont>> = LazyLock::new(|| {
    let glyphs = font8x8::GLYPHS
        .iter()
        .filter_map(|&(cp, rows)| {
            let c = char::from_u32(cp)?;
            let pixels = rows.iter().flat_map(|&row| (0..8).map(move |x| row >> x & 1)).collect();
            Some((c, BitmapGlyph { width: 8, pixels }))
        })
        .collect();
    Arc::new(BitmapFont::new("font8x8".into(), 8, 8, glyphs))
});

/// Where glyphs come from.
#[derive(Debug, Clone)]
pub enum Font {
    Outline(OutlineFont),
    Bitmap(Arc<BitmapFont>),
}

/// A font at one size: the cell and where the baseline sits in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Cell size in pixels, tracking and leading included.
    pub cell: (u32, u32),
    /// Pixels from the top of the cell down to the baseline.
    pub baseline: f32,
    /// Font units to pixels for outline fonts; the whole-number enlargement for bitmap fonts.
    pub scale: f32,
    /// Pixels added left of each glyph: half the tracking.
    pub offset: (f32, f32),
}

impl Font {
    /// The built-in font: Daniel Hepper's public-domain font8x8 (basic Latin, Latin-1 and Greek).
    pub fn builtin() -> Self {
        Self::Bitmap(BUILTIN.clone())
    }

    /// Reads TrueType, OpenType or a collection (its first face), BDF or PSF 1/2, by content.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        Self::parse_shared(Arc::from(bytes))
    }

    /// [`Font::parse`] of bytes held elsewhere; outline fonts keep them without copying.
    pub fn parse_shared(bytes: Arc<[u8]>) -> Result<Self, Error> {
        match bytes.get(..4) {
            Some(b"wOFF") => Err(Error::UnsupportedFont("WOFF")),
            Some(b"wOF2") => Err(Error::UnsupportedFont("WOFF2")),
            Some([0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf") => Ok(Self::Outline(OutlineFont::shared(bytes, 0)?)),
            Some([0x72, 0xb5, 0x4a, 0x86] | [0x36, 0x04, ..]) => Ok(Self::Bitmap(Arc::new(psf::parse(&bytes)?))),
            _ if bytes.starts_with(b"STARTFONT") => Ok(Self::Bitmap(Arc::new(bdf::parse(&bytes)?))),
            _ if bytes.starts_with(b"MZ") => Err(Error::UnsupportedFont("Windows FON")),
            _ if bytes.starts_with(b"\x01fcp") => Err(Error::UnsupportedFont("PCF")),
            _ => Err(Error::Font("not a TTF, OTF, BDF or PSF font".into())),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Outline(f) => f.name(),
            Self::Bitmap(f) => &f.name,
        }
    }

    pub fn has(&self, c: char) -> bool {
        match self {
            Self::Outline(f) => f.has(c),
            Self::Bitmap(f) => f.glyph(c).is_some(),
        }
    }

    /// Whether the font is made of pixels, which scale by whole numbers.
    pub fn is_bitmap(&self) -> bool {
        matches!(self, Self::Bitmap(_))
    }

    /// The cell at `size` pixels (the em for outline fonts; bitmap fonts take the whole-number
    /// enlargement closest to `size / height`, 0 for none), widened by `tracking` and heightened
    /// by `leading` pixels.
    pub fn metrics(&self, size: f32, tracking: i32, leading: i32) -> Metrics {
        let (cell, baseline, scale) = match self {
            Self::Outline(f) => f.metrics(size),
            Self::Bitmap(f) => {
                let scale = if size > 0.0 {
                    (size / f.height as f32).round().max(1.0)
                } else {
                    1.0
                };
                let s = scale as u32;
                ((f.width * s, f.height * s), 0.0, scale)
            }
        };
        let w = (i64::from(cell.0) + i64::from(tracking)).clamp(1, 256) as u32;
        let h = (i64::from(cell.1) + i64::from(leading)).clamp(1, 256) as u32;
        let offset = (
            (w as f32 - cell.0 as f32) / 2.0,
            ((h as f32 - cell.1 as f32) / 2.0).floor(),
        );
        Metrics {
            cell: (w, h),
            baseline: baseline + offset.1,
            scale,
            offset,
        }
    }

    /// Whether `c` takes two cells in this font: it advances by more than one and a half cells.
    pub fn advances_wide(&self, c: char, metrics: &Metrics) -> bool {
        match self {
            Self::Outline(f) => f
                .advance(c)
                .is_some_and(|a| a * metrics.scale > 1.5 * (metrics.cell.0 as f32 - 2.0 * metrics.offset.0)),
            Self::Bitmap(f) => f.glyph(c).is_some_and(|g| g.width > f.width + f.width / 2),
        }
    }

    /// The coverage of `c` in a cell `width` pixels wide (one or two cells), row by row.
    pub fn rasterize(&self, c: char, metrics: &Metrics, width: u32) -> Option<Vec<f32>> {
        let height = metrics.cell.1;
        match self {
            Self::Outline(_) => Some(self.outline(c, metrics)?.rasterize(width, height)),
            Self::Bitmap(f) => {
                let glyph = f.glyph(c)?;
                let s = metrics.scale as u32;
                let (ox, oy) = (metrics.offset.0.floor() as i64, metrics.offset.1 as i64);
                let mut out = vec![0.0; width as usize * height as usize];
                for y in 0..f.height * s {
                    for x in 0..glyph.width * s {
                        let v = glyph.pixels[((y / s) * glyph.width + x / s) as usize];
                        let (tx, ty) = (i64::from(x) + ox, i64::from(y) + oy);
                        if v != 0 && tx >= 0 && ty >= 0 && tx < i64::from(width) && ty < i64::from(height) {
                            out[(ty * i64::from(width) + tx) as usize] = 1.0;
                        }
                    }
                }
                Some(out)
            }
        }
    }

    /// The outline of `c` in its cell, in pixels with y down: the font's own for outline fonts,
    /// a square per pixel for bitmap fonts.
    pub fn outline(&self, c: char, metrics: &Metrics) -> Option<Outline> {
        match self {
            Self::Outline(f) => f.outline(c, metrics),
            Self::Bitmap(f) => {
                let glyph = f.glyph(c)?;
                let s = metrics.scale;
                let mut out = Outline::new();
                for y in 0..f.height {
                    let mut x = 0;
                    while x < glyph.width {
                        if glyph.pixels[(y * glyph.width + x) as usize] == 0 {
                            x += 1;
                            continue;
                        }
                        let start = x;
                        while x < glyph.width && glyph.pixels[(y * glyph.width + x) as usize] != 0 {
                            x += 1;
                        }
                        let (x0, y0) = (
                            start as f32 * s + metrics.offset.0.floor(),
                            y as f32 * s + metrics.offset.1,
                        );
                        out.rect(x0, y0, x0 + (x - start) as f32 * s, y0 + s);
                    }
                }
                Some(out)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_font_has_ascii_latin_and_greek() {
        let font = Font::builtin();
        assert!(('!'..='~').all(|c| font.has(c)));
        assert!(font.has('é') && font.has('Ω'));
        let m = font.metrics(16.0, 0, 0);
        assert_eq!(m.cell, (16, 16));
        let a = font.rasterize('A', &m, 16).unwrap();
        // 'A' in font8x8: ..XX.... on the first row, doubled.
        assert_eq!(&a[..8], &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn unsupported_formats_say_so() {
        assert_eq!(Font::parse(b"wOFF....").unwrap_err(), Error::UnsupportedFont("WOFF"));
        assert!(Font::parse(b"hello").is_err());
    }
}
