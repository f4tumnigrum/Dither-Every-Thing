//! Glyph atlases: the coverage of every character of a set at one cell size, and what the
//! matchers derive from it.
//!
//! An atlas is built once per (font, size, character set, options). Its id is a hash of its
//! content, so two builds that draw the same pixels share an id however they were asked for.

use std::collections::HashMap;
use std::sync::Arc;

use dither_base::{GlyphAtlas, Plane};

use crate::font::{Font, Metrics};
use crate::sample::resample_slice;
use crate::{Charset, Error, procedural};

/// How to build an atlas.
#[derive(Debug, Clone, PartialEq)]
pub struct AtlasOptions {
    pub charset: Charset,
    /// The em size in pixels for outline fonts; bitmap fonts take the closest whole-number
    /// enlargement of their line height (0 keeps them as they are).
    pub size: f32,
    /// Pixels added to each cell's width.
    pub tracking: i32,
    /// Pixels added to each cell's height.
    pub leading: i32,
    /// A cell size to use instead of the font's; glyphs are centred in it.
    pub cell: Option<(u32, u32)>,
    /// Draw blocks, mosaics, shades, braille and box drawing from their definition rather than
    /// from the font, so they tile exactly.
    pub procedural: bool,
}

impl Default for AtlasOptions {
    fn default() -> Self {
        Self {
            charset: Charset::Ascii,
            size: 16.0,
            tracking: 0,
            leading: 0,
            cell: None,
            procedural: true,
        }
    }
}

/// The cell and placement `options` give `font`.
pub fn metrics(font: &Font, options: &AtlasOptions) -> Metrics {
    let m = font.metrics(options.size, options.tracking, options.leading);
    match options.cell {
        Some((w, h)) => {
            let dx = ((w as f32 - m.cell.0 as f32) / 2.0).floor();
            let dy = ((h as f32 - m.cell.1 as f32) / 2.0).floor();
            Metrics {
                cell: (w, h),
                baseline: m.baseline + dy,
                scale: m.scale,
                offset: (m.offset.0 + dx, m.offset.1 + dy),
            }
        }
        None => m,
    }
}

/// Rasterizes `options.charset` from `font` (the built-in font8x8 when `None`) and procedural
/// shapes. Characters neither can draw are left out; a space is always in.
pub fn build(font: Option<&Font>, options: &AtlasOptions) -> Result<GlyphAtlas, Error> {
    let builtin;
    let font = match font {
        Some(f) => f,
        None => {
            builtin = Font::builtin();
            &builtin
        }
    };
    let m = metrics(font, options);
    let (w, h) = m.cell;
    if !(1..=256).contains(&w) || !(1..=256).contains(&h) {
        return Err(Error::CellSize(w, h));
    }
    let mut chars = Vec::new();
    let mut coverage = Vec::new();
    let mut wide = Vec::new();
    for c in options.charset.chars() {
        let drawn = if options.procedural || !font.has(c) {
            procedural::shape(c, w, h).map(|s| (s.coverage(w, h), false))
        } else {
            None
        };
        let drawn = drawn.or_else(|| {
            if !font.has(c) {
                return None;
            }
            let is_wide = font.advances_wide(c, &m);
            font.rasterize(c, &m, if is_wide { 2 * w } else { w })
                .map(|cov| (cov, is_wide))
        });
        let drawn = drawn.or_else(|| (c == ' ').then(|| (vec![0.0; (w * h) as usize], false)));
        if let Some((cov, is_wide)) = drawn {
            chars.push(c);
            coverage.push(cov);
            wide.push(is_wide);
        }
    }
    if chars.is_empty() {
        return Err(Error::EmptyAtlas);
    }
    Ok(with_id(GlyphAtlas {
        cell: (w, h),
        chars,
        coverage,
        wide,
        id: 0,
    }))
}

/// `atlas` with its id set to the hash of its content.
pub fn with_id(mut atlas: GlyphAtlas) -> GlyphAtlas {
    atlas.id = content_id(&atlas);
    atlas
}

/// A hash of the cell size, characters, widths and coverage bits.
pub fn content_id(atlas: &GlyphAtlas) -> u64 {
    use dither_base::hash::mix64;
    let mut h = mix64(u64::from(atlas.cell.0) << 32 | u64::from(atlas.cell.1));
    let mut feed = |v: u64| h = mix64(h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    for ((c, cov), wide) in atlas.chars.iter().zip(&atlas.coverage).zip(&atlas.wide) {
        feed(u64::from(*c as u32) | u64::from(*wide) << 32);
        for pair in cov.chunks(2) {
            let a = u64::from(pair[0].to_bits());
            let b = pair.get(1).map_or(0, |v| u64::from(v.to_bits()));
            feed(a << 32 | b);
        }
    }
    h
}

/// What the matchers know of each glyph.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphInfo {
    /// Mean coverage.
    pub density: f32,
    /// Density scaled so the sparsest glyph of the atlas is 0 and the densest 1.
    pub normalized: f32,
    /// Mean coverage of 2×2, 3×3 and 4×4 regions, row by row.
    pub d2: [f32; 4],
    pub d3: [f32; 9],
    pub d4: [f32; 16],
    /// The direction strokes run, in radians in `0..π` with y down: 0 is `-`, π/2 is `|`, π/4 is `\`
    /// and 3π/4 is `/` (steeper in tall cells).
    pub orientation: f32,
    /// How much the glyph runs one way: 0 for none (a dot, a blank), 1 for a straight line.
    pub coherence: f32,
}

/// An atlas with the analysis matchers need.
#[derive(Debug, Clone)]
pub struct GlyphSet {
    pub atlas: Arc<GlyphAtlas>,
    pub info: Vec<GlyphInfo>,
    /// The coarsest grid of equal blocks on which every glyph is flat, when there is one of at
    /// most 64 blocks: 2×3 for sextants, 2×4 for octants. Matching on it is exact.
    pub exact_grid: Option<(u32, u32)>,
    index: HashMap<char, usize>,
}

impl GlyphSet {
    pub fn new(atlas: Arc<GlyphAtlas>) -> Self {
        let (w, h) = atlas.cell;
        let mut info: Vec<GlyphInfo> = atlas
            .coverage
            .iter()
            .zip(&atlas.wide)
            .map(|(cov, &wide)| analyse(cov, if wide { 2 * w } else { w }, h))
            .collect();
        let (lo, hi) = info.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), g| {
            (lo.min(g.density), hi.max(g.density))
        });
        for g in &mut info {
            g.normalized = if hi > lo { (g.density - lo) / (hi - lo) } else { 0.0 };
        }
        let index = atlas.chars.iter().enumerate().map(|(i, &c)| (c, i)).rev().collect();
        let exact_grid = exact_grid(&atlas);
        Self {
            atlas,
            info,
            exact_grid,
            index,
        }
    }

    pub fn len(&self) -> usize {
        self.atlas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.atlas.is_empty()
    }

    pub fn cell(&self) -> (u32, u32) {
        self.atlas.cell
    }

    pub fn index_of(&self, c: char) -> Option<usize> {
        self.index.get(&c).copied()
    }

    pub fn has_wide(&self) -> bool {
        self.atlas.wide.iter().any(|&w| w)
    }

    pub fn has_half(&self) -> bool {
        self.atlas.wide.iter().any(|&w| !w)
    }

    /// Glyph `i`'s width in pixels.
    pub fn width_of(&self, i: usize) -> u32 {
        self.atlas.cell.0 * if self.atlas.wide[i] { 2 } else { 1 }
    }

    /// Glyph `i`'s coverage area-resampled to `cols × rows` per cell (`2·cols` for wide glyphs).
    /// On the exact grid, each block's own value, which area sampling would blur where block
    /// edges fall inside pixels.
    pub fn coverage_at(&self, i: usize, cols: u32, rows: u32) -> Plane<f32> {
        let (w, h) = (self.width_of(i), self.atlas.cell.1);
        let cols = if self.atlas.wide[i] { 2 * cols } else { cols };
        if self.exact_grid.is_some_and(|(gx, gy)| (gx, gy) == (cols, rows)) {
            return block_values(&self.atlas.coverage[i], w, h, cols, rows);
        }
        resample_slice(&self.atlas.coverage[i], w, h, cols, rows)
    }
}

fn analyse(coverage: &[f32], w: u32, h: u32) -> GlyphInfo {
    let n = coverage.len().max(1) as f32;
    let density = coverage.iter().sum::<f32>() / n;
    let grid = |k: u32| resample_slice(coverage, w, h, k, k).into_vec();
    let (d2, d3, d4) = (grid(2), grid(3), grid(4));
    let (orientation, coherence) = orientation(coverage, w as usize, h as usize);
    GlyphInfo {
        density,
        normalized: 0.0,
        d2: d2.try_into().expect("4"),
        d3: d3.try_into().expect("9"),
        d4: d4.try_into().expect("16"),
        orientation,
        coherence,
    }
}

/// The stroke direction and its coherence from the structure tensor of Sobel gradients summed
/// over the glyph (Bigün & Granlund, 1987), with the outside taken as blank.
pub fn orientation(values: &[f32], w: usize, h: usize) -> (f32, f32) {
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            0.0
        } else {
            values[y as usize * w + x as usize]
        }
    };
    let (mut jxx, mut jxy, mut jyy) = (0.0f64, 0.0f64, 0.0f64);
    for y in -1..=h as isize {
        for x in -1..=w as isize {
            let gx = at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x - 1, y)
                - at(x - 1, y + 1);
            let gy = at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
                - at(x - 1, y - 1)
                - 2.0 * at(x, y - 1)
                - at(x + 1, y - 1);
            jxx += f64::from(gx * gx);
            jxy += f64::from(gx * gy);
            jyy += f64::from(gy * gy);
        }
    }
    tensor_direction(jxx as f32, jxy as f32, jyy as f32)
}

/// `(tangent angle in 0..π, coherence)` of a structure tensor: the tangent runs across the
/// dominant gradient.
pub fn tensor_direction(jxx: f32, jxy: f32, jyy: f32) -> (f32, f32) {
    let trace = jxx + jyy;
    if trace <= 1e-12 {
        return (0.0, 0.0);
    }
    let diff = jxx - jyy;
    let coherence = ((diff * diff + 4.0 * jxy * jxy).sqrt() / trace).min(1.0);
    let gradient = 0.5 * libm::atan2f(2.0 * jxy, diff);
    let tangent = (gradient + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::PI);
    (tangent, coherence)
}

/// The coverage at the pixel holding each block's centre.
fn block_values(coverage: &[f32], w: u32, h: u32, cols: u32, rows: u32) -> Plane<f32> {
    Plane::from_fn(cols, rows, |bx, by| {
        let x = ((2 * bx + 1) * w / (2 * cols)).min(w - 1);
        let y = ((2 * by + 1) * h / (2 * rows)).min(h - 1);
        coverage[(y * w + x) as usize]
    })
}

/// The coarsest block grid (at most 64 blocks) that every glyph is flat on, if any: drawing each
/// block in its centre value, with block edges inside pixels shared by area, gives the coverage.
fn exact_grid(atlas: &GlyphAtlas) -> Option<(u32, u32)> {
    let (w, h) = atlas.cell;
    let mut candidates: Vec<(u32, u32)> = (1..=w.min(8))
        .flat_map(|gx| (1..=h.min(8)).map(move |gy| (gx, gy)))
        .collect();
    candidates.sort_by_key(|&(gx, gy)| (gx * gy, gy, gx));
    // Glyphs with the most varied coverage first, so a failing grid fails fast.
    let mut order: Vec<usize> = (0..atlas.len()).collect();
    let spread = |i: usize| {
        let c = &atlas.coverage[i];
        c.iter().filter(|&&v| v > 0.01 && v < 0.99).count()
    };
    order.sort_by_key(|&i| std::cmp::Reverse(spread(i)));
    candidates.into_iter().find(|&(gx, gy)| {
        order.iter().all(|&i| {
            let cw = if atlas.wide[i] { 2 * w } else { w };
            let gw = if atlas.wide[i] { 2 * gx } else { gx };
            let cov = &atlas.coverage[i];
            let blocks = block_values(cov, cw, h, gw, gy);
            let back = resample_slice(blocks.as_slice(), gw, gy, cw, h);
            back.as_slice().iter().zip(cov).all(|(a, b)| (a - b).abs() < 0.02)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(charset: Charset, cell: (u32, u32)) -> GlyphSet {
        // The built-in font at its own width, centred in the cell.
        let options = AtlasOptions {
            charset,
            size: cell.0 as f32,
            cell: Some(cell),
            ..AtlasOptions::default()
        };
        GlyphSet::new(Arc::new(build(None, &options).unwrap()))
    }

    #[test]
    fn mosaics_have_exact_grids() {
        assert_eq!(set(Charset::Sextants, (8, 12)).exact_grid, Some((2, 3)));
        assert_eq!(set(Charset::Octants, (8, 16)).exact_grid, Some((2, 4)));
        assert_eq!(set(Charset::Quadrants, (8, 16)).exact_grid, Some((2, 2)));
        // Sextant rows split pixels at 16/3; still exact on the 2×3 grid.
        assert_eq!(set(Charset::Sextants, (8, 16)).exact_grid, Some((2, 3)));
        assert_eq!(set(Charset::Ascii, (8, 16)).exact_grid, None);
    }

    #[test]
    fn orientation_of_strokes() {
        let s = set(Charset::Edges, (8, 16));
        let angle = |c: char| s.info[s.index_of(c).unwrap()].orientation;
        let near = |a: f32, b: f32| {
            let d = (a - b).rem_euclid(std::f32::consts::PI);
            d.min(std::f32::consts::PI - d) < 0.2
        };
        assert!(near(angle('-'), 0.0), "{}", angle('-'));
        assert!(near(angle('|'), std::f32::consts::FRAC_PI_2), "{}", angle('|'));
        let slash = angle('/');
        assert!(slash > 1.6 && slash < 3.1, "{slash}");
        let backslash = angle('\\');
        assert!(backslash > 0.05 && backslash < 1.55, "{backslash}");
    }

    #[test]
    fn ids_follow_content() {
        let a = set(Charset::Shades, (8, 16));
        let b = set(Charset::Custom(" ░▒▓█".into()), (8, 16));
        assert_eq!(a.atlas.id, b.atlas.id);
        assert_ne!(a.atlas.id, set(Charset::Shades, (8, 8)).atlas.id);
        let densities: Vec<f32> = a.info.iter().map(|g| g.normalized).collect();
        assert_eq!(densities, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    }
}
