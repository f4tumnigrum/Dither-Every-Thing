//! Text portraits: a given text fills the grid in reading order, and the picture shows through
//! the text's colour or its weight.

use dither_base::{Cell, CharGrid, Image, cell_flags};
use dither_color::{Rgb8, Space};

use crate::color::{rgb_u32, to_linear};
use crate::convert::{Layout, grid_size};
use crate::sample::resample;

/// How the picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modulate {
    /// Each character takes the cell's colour, over the background.
    Color,
    /// Each character takes the cell's tone in the ink colour, over the background.
    Brightness,
    /// The ink colour throughout; cells brighter than half are bold.
    Weight,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PortraitOptions {
    pub text: String,
    pub layout: Layout,
    pub modulate: Modulate,
    pub ink: Rgb8,
    pub background: Rgb8,
    /// Leave out whitespace so the text runs without gaps.
    pub skip_spaces: bool,
    /// Blend the colour toward the background by how dark the cell is, so dark areas recede.
    pub fade: f32,
}

impl Default for PortraitOptions {
    fn default() -> Self {
        Self {
            text: "DITHER ".into(),
            layout: Layout::Columns(80),
            modulate: Modulate::Color,
            ink: Rgb8::WHITE,
            background: Rgb8::BLACK,
            skip_spaces: true,
            fade: 0.0,
        }
    }
}

/// The portrait of `image` (linear light) at the grid `cell` size gives with `options.layout`.
pub fn portrait(image: &Image, cell: (u32, u32), atlas: u64, options: &PortraitOptions) -> CharGrid {
    let (cols, rows) = grid_size((image.width(), image.height()), cell, options.layout);
    let planes: Vec<_> = image.color_planes().iter().map(|p| resample(p, cols, rows)).collect();
    let mut chars: Vec<char> = options
        .text
        .chars()
        .filter(|c| !c.is_control() && !(options.skip_spaces && c.is_whitespace()))
        .filter(|c| !crate::charset::is_wide(*c))
        .collect();
    if chars.is_empty() {
        chars.push('#');
    }
    let mut grid = CharGrid::new(cols, rows, cell, atlas);
    let bg = rgb_u32(options.background);
    let back = options.background.linear();
    let ink = options.ink.linear();
    for (i, out) in grid.cells.iter_mut().enumerate() {
        let (x, y) = ((i as u32) % cols, (i as u32) / cols);
        let rgb = match planes.as_slice() {
            [g] => [g.get(x, y); 3],
            p => [p[0].get(x, y), p[1].get(x, y), p[2].get(x, y)],
        }
        .map(|v| v.clamp(0.0, 1.0));
        let tone = Space::Srgb.tone(rgb);
        let c = chars[i % chars.len()];
        let mut ch = c as u32;
        let mut fg = match options.modulate {
            Modulate::Color => rgb,
            Modulate::Brightness => {
                let t = to_linear(Space::Srgb, [tone; 3])[0];
                [0, 1, 2].map(|k| back[k] + (ink[k] - back[k]) * t)
            }
            Modulate::Weight => {
                if tone > 0.5 {
                    ch |= cell_flags::BOLD;
                }
                ink
            }
        };
        if options.fade > 0.0 {
            let keep = (tone + (1.0 - options.fade.clamp(0.0, 1.0))).clamp(0.0, 1.0);
            fg = [0, 1, 2].map(|k| back[k] + (fg[k] - back[k]) * keep);
        }
        *out = Cell {
            ch,
            fg: rgb_u32(Rgb8::from_linear(fg)),
            bg,
        };
    }
    grid
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout as Planes, Plane, Transfer};

    use super::*;

    #[test]
    fn text_fills_in_order_and_takes_the_colour() {
        let planes = (0..3)
            .map(|c| Plane::from_fn(40, 20, |x, _| if c == 0 { x as f32 / 40.0 } else { 0.0 }))
            .collect();
        let image = Image::new(Planes::Rgb, Transfer::Linear, planes).unwrap();
        let options = PortraitOptions {
            text: "AB C".into(),
            layout: Layout::Columns(10),
            ..PortraitOptions::default()
        };
        let grid = portrait(&image, (8, 16), 0, &options);
        assert_eq!(grid.cols, 10);
        let text: String = grid.cells.iter().take(7).map(Cell::char).collect();
        assert_eq!(text, "ABCABCA");
        let red = |c: Cell| Rgb8::from_u32(c.fg).r;
        assert!(red(grid.get(9, 0)) > red(grid.get(0, 0)));
        let weighted = portrait(
            &image,
            (8, 16),
            0,
            &PortraitOptions {
                modulate: Modulate::Weight,
                ..options
            },
        );
        assert!(weighted.get(9, 0).has(cell_flags::BOLD) || !weighted.get(0, 0).has(cell_flags::BOLD));
    }
}
