//! TrueType and OpenType fonts through `ttf-parser`, rasterized by [`crate::raster`].

use std::sync::Arc;

use super::Metrics;
use crate::Error;
use crate::raster::{Outline, Segment};

/// An outline font's bytes and the metrics read from them once.
#[derive(Debug, Clone)]
pub struct OutlineFont {
    data: Arc<[u8]>,
    index: u32,
    name: String,
    units_per_em: f32,
    ascender: f32,
    descender: f32,
    line_gap: f32,
    /// The advance of a half-width character, in font units.
    advance: f32,
}

impl OutlineFont {
    /// Face `index` of a font file or collection.
    pub fn new(bytes: &[u8], index: u32) -> Result<Self, Error> {
        Self::shared(Arc::from(bytes), index)
    }

    /// Face `index` of font bytes held elsewhere, without copying them.
    pub fn shared(data: Arc<[u8]>, index: u32) -> Result<Self, Error> {
        let face = ttf_parser::Face::parse(&data, index).map_err(|e| Error::Font(e.to_string()))?;
        let name = face
            .names()
            .into_iter()
            .filter(|n| n.name_id == ttf_parser::name_id::FULL_NAME || n.name_id == ttf_parser::name_id::FAMILY)
            .filter_map(|n| n.to_string())
            .next()
            .unwrap_or_else(|| "font".into());
        let units_per_em = f32::from(face.units_per_em().max(1));
        // The typographic metrics when the font asks for them, else hhea, as browsers do.
        let (ascender, descender, line_gap) = match (
            face.typographic_ascender(),
            face.typographic_descender(),
            face.typographic_line_gap(),
        ) {
            (Some(a), Some(d), Some(g)) if a > d => (f32::from(a), f32::from(d), f32::from(g)),
            _ => (
                f32::from(face.ascender()),
                f32::from(face.descender()),
                f32::from(face.line_gap()),
            ),
        };
        // Monospaced fonts advance every character the same; for the rest '0' stands for a cell,
        // as CSS's `ch` unit does.
        let advance = ['0', 'M', 'a']
            .iter()
            .find_map(|&c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)))
            .map_or(units_per_em / 2.0, f32::from);
        Ok(Self {
            data,
            index,
            name,
            units_per_em,
            ascender,
            descender,
            line_gap: line_gap.max(0.0),
            advance,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, self.index).expect("parsed once already")
    }

    pub fn has(&self, c: char) -> bool {
        self.face().glyph_index(c).is_some_and(|g| g.0 != 0)
    }

    /// The horizontal advance of `c` in font units.
    pub fn advance(&self, c: char) -> Option<f32> {
        let face = self.face();
        face.glyph_index(c)
            .and_then(|g| face.glyph_hor_advance(g))
            .map(f32::from)
    }

    /// `(cell, baseline, scale)` at an em of `size` pixels.
    pub(super) fn metrics(&self, size: f32) -> ((u32, u32), f32, f32) {
        let scale = size.max(1.0) / self.units_per_em;
        let width = (self.advance * scale).round().max(1.0) as u32;
        let height = ((self.ascender - self.descender + self.line_gap) * scale)
            .round()
            .max(1.0) as u32;
        let baseline = ((self.ascender + self.line_gap / 2.0) * scale).round();
        ((width, height), baseline, scale)
    }

    /// The outline of `c` placed in its cell: on the baseline, centred by its advance in one cell
    /// or, for wide characters, two.
    pub(super) fn outline(&self, c: char, m: &Metrics) -> Option<Outline> {
        let face = self.face();
        let glyph = face.glyph_index(c).filter(|g| g.0 != 0)?;
        let advance = face.glyph_hor_advance(glyph).map_or(self.advance, f32::from) * m.scale;
        let inner = m.cell.0 as f32 - 2.0 * m.offset.0;
        let cells = if advance > 1.5 * inner { 2.0 } else { 1.0 };
        let span = m.cell.0 as f32 * cells;
        let dx = ((span - advance) / 2.0).max(0.0);
        let mut builder = Builder {
            out: Outline::new(),
            scale: m.scale,
            dx,
            baseline: m.baseline,
        };
        face.outline_glyph(glyph, &mut builder);
        Some(builder.out)
    }
}

struct Builder {
    out: Outline,
    scale: f32,
    dx: f32,
    baseline: f32,
}

impl Builder {
    fn p(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.scale + self.dx, self.baseline - y * self.scale]
    }
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.out.segments.push(Segment::Move(p));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.out.segments.push(Segment::Line(p));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.p(x1, y1), self.p(x, y));
        self.out.segments.push(Segment::Quad(c, p));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, p) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        self.out.segments.push(Segment::Cubic(a, b, p));
    }

    fn close(&mut self) {
        self.out.segments.push(Segment::Close);
    }
}
