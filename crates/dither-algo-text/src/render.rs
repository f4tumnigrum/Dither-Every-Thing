//! Drawing a character grid with its atlas: the image previews and raster exports show, the same
//! pixels the display worker draws from the same atlas.

use std::collections::HashMap;

use dither_base::{CharGrid, GlyphAtlas, Image, Layout, Plane, Transfer, cell_flags};
use dither_color::{Palette, Rgb8, Space};

use crate::color::{self, AnsiColors};
use crate::procedural;

/// How to draw a grid.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderOptions {
    /// Where ink and paper mix at partly covered pixels. sRGB is how terminals and browsers
    /// blend text, and what the default fit assumes.
    pub space: Space,
    /// The colours of indexed cells, when [`RenderOptions::palette`] is not given.
    pub ansi: AnsiColors,
    /// The colours of indexed cells, overriding `ansi`.
    pub palette: Option<Palette>,
    /// Each atlas pixel becomes `scale × scale` pixels.
    pub scale: u32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            space: Space::Srgb,
            ansi: AnsiColors::Xterm,
            palette: None,
            scale: 1,
        }
    }
}

/// The 256 colours indexed cells refer to under `options`.
pub fn index_table(options: &RenderOptions) -> [u32; 256] {
    match &options.palette {
        Some(p) => std::array::from_fn(|i| color::rgb_u32(p.colors().get(i).copied().unwrap_or(Rgb8::BLACK))),
        None => options.ansi.table(),
    }
}

/// `grid` as a linear-light RGB image of `cols · cell.0 × rows · cell.1` pixels (times the scale),
/// drawn with `atlas`. Characters the atlas lacks are drawn procedurally if they can be, else
/// left as background.
pub fn render(grid: &CharGrid, atlas: &GlyphAtlas, options: &RenderOptions) -> Image {
    let (cw, ch) = atlas.cell;
    let s = options.scale.max(1);
    let (w, h) = (grid.cols * cw * s, grid.rows * ch * s);
    let index: HashMap<char, usize> = atlas.chars.iter().enumerate().map(|(i, &c)| (c, i)).rev().collect();
    let mut extra: HashMap<(char, bool), Vec<f32>> = HashMap::new();
    let table = index_table(options);
    let space = options.space;
    let mut planes = [
        vec![0.0f32; (w * h) as usize],
        vec![0.0; (w * h) as usize],
        vec![0.0; (w * h) as usize],
    ];
    for row in 0..grid.rows {
        for col in 0..grid.cols {
            let cell = grid.get(col, row);
            if cell.has(cell_flags::CONTINUATION) && col > 0 {
                continue;
            }
            let indexed = cell.has(cell_flags::INDEXED);
            let fg = space.color(color::resolve(cell.fg, indexed, &table).linear());
            let bg = space.color(color::resolve(cell.bg, indexed, &table).linear());
            let c = cell.char();
            let wide = cell.has(cell_flags::WIDE) && col + 1 < grid.cols;
            let gw = if wide { 2 * cw } else { cw };
            let coverage: Option<&[f32]> = match index.get(&c) {
                Some(&i) if atlas.wide[i] == wide => Some(&atlas.coverage[i]),
                _ => extra
                    .entry((c, wide))
                    .or_insert_with(|| {
                        procedural::shape(c, gw, ch)
                            .map_or_else(|| vec![0.0; (gw * ch) as usize], |s| s.coverage(gw, ch))
                    })
                    .as_slice()
                    .into(),
            };
            let coverage = coverage.unwrap_or_default();
            for y in 0..ch * s {
                let py = row * ch * s + y;
                for x in 0..gw * s {
                    let px = col * cw * s + x;
                    if px >= w {
                        break;
                    }
                    let a = coverage.get(((y / s) * gw + x / s) as usize).copied().unwrap_or(0.0);
                    let mixed = [0, 1, 2].map(|k| a * fg[k] + (1.0 - a) * bg[k]);
                    let lin = color::to_linear(space, mixed);
                    let at = (py * w + px) as usize;
                    for k in 0..3 {
                        planes[k][at] = lin[k];
                    }
                }
            }
        }
    }
    let planes = planes
        .into_iter()
        .map(|data| Plane::from_vec(w, h, data).expect("sized"))
        .collect();
    Image::new(Layout::Rgb, Transfer::Linear, planes).expect("three planes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::{AtlasOptions, build};
    use crate::{Cell, Charset};

    #[test]
    fn half_blocks_draw_both_colours() {
        let atlas = build(
            None,
            &AtlasOptions {
                charset: Charset::Half,
                cell: Some((2, 4)),
                ..AtlasOptions::default()
            },
        )
        .unwrap();
        let mut grid = CharGrid::new(1, 1, atlas.cell, atlas.id);
        grid.set(0, 0, Cell::new('▀', 0xff0000, 0x0000ff));
        let image = render(&grid, &atlas, &RenderOptions::default());
        assert_eq!((image.width(), image.height()), (2, 4));
        let px = |x, y| Rgb8::from_linear([0, 1, 2].map(|c| image.planes()[c].get(x, y)));
        assert_eq!(px(1, 1), Rgb8::new(255, 0, 0));
        assert_eq!(px(0, 3), Rgb8::new(0, 0, 255));
        // Indexed colours go through the table.
        grid.set(
            0,
            0,
            Cell {
                ch: '█' as u32 | cell_flags::INDEXED,
                fg: 1,
                bg: 0,
            },
        );
        let image = render(
            &grid,
            &atlas,
            &RenderOptions {
                ansi: AnsiColors::Vga,
                ..RenderOptions::default()
            },
        );
        assert_eq!(
            Rgb8::from_linear([0, 1, 2].map(|c| image.planes()[c].get(0, 0))),
            Rgb8::new(0xaa, 0, 0)
        );
    }
}
