//! The color limits of retro hardware (design §9.2): each cell of the screen may show only a few
//! colors, chosen under the machine's rules.
//!
//! | Mode | Cell | Rule |
//! |---|---|---|
//! | ZX Spectrum | 8×8 | ink and paper, one BRIGHT bit for both |
//! | NES | 16×16 | one of 4 sub-palettes of 3 colors, plus a shared background |
//! | C64 hires | 8×8 | any 2 of 16 |
//! | C64 multicolour | 4×8 double-wide pixels | any 3 of 16, plus a shared background |
//! | Game Boy Color | 8×8 | one of 8 palettes of 4 colors from 15-bit RGB |
//! | Teletext | 2×3 mosaic | foreground and background per row, changed by control characters that take a cell |
//!
//! The solver follows the plan: optimize the sub-palettes over the whole image (k-means over the
//! cells, where a cluster's centre is a sub-palette and a cell's distance is what it costs under
//! it), choose the best subset for each cell, then dither each cell with only its colors. Costs
//! allow for dithering: a pixel between two of a cell's colors costs what their mix would, plus a
//! little for the pattern, so cells pick colors that can be mixed rather than only the nearest.

mod attribute;
mod cells;
mod cost;
mod dither;
mod subpalette;
mod teletext;

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::{Palette, Rgb8, Space};

pub use dither::Dither;

use crate::Error;

/// A machine's color rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    #[default]
    ZxSpectrum,
    Nes,
    C64Hires,
    C64Multicolor,
    GameBoyColor,
    Teletext,
}

impl Mode {
    pub const ALL: [Mode; 6] = [
        Mode::ZxSpectrum,
        Mode::Nes,
        Mode::C64Hires,
        Mode::C64Multicolor,
        Mode::GameBoyColor,
        Mode::Teletext,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ZxSpectrum => "zx-spectrum",
            Self::Nes => "nes",
            Self::C64Hires => "c64-hires",
            Self::C64Multicolor => "c64-multicolor",
            Self::GameBoyColor => "gbc",
            Self::Teletext => "teletext",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ZxSpectrum => "ZX Spectrum",
            Self::Nes => "NES",
            Self::C64Hires => "C64 hires",
            Self::C64Multicolor => "C64 multicolour",
            Self::GameBoyColor => "Game Boy Color",
            Self::Teletext => "Teletext",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// The cell size in output pixels.
    pub const fn cell(self) -> [u32; 2] {
        match self {
            Self::Nes => [16, 16],
            Self::Teletext => [2, 3],
            _ => [8, 8],
        }
    }

    /// The most colors one cell can show.
    pub const fn colors_per_cell(self) -> usize {
        match self {
            Self::ZxSpectrum | Self::C64Hires | Self::Teletext => 2,
            Self::Nes | Self::C64Multicolor | Self::GameBoyColor => 4,
        }
    }

    /// The machine's screen size, which the mode does not require.
    pub const fn screen(self) -> [u32; 2] {
        match self {
            Self::ZxSpectrum => [256, 192],
            Self::Nes => [256, 240],
            Self::C64Hires | Self::C64Multicolor => [320, 200],
            Self::GameBoyColor => [160, 144],
            Self::Teletext => [80, 75],
        }
    }
}

/// How the solver measures and dithers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Where colors are compared and error spreads.
    pub space: Space,
    pub dither: Dither,
    /// How much of the error diffusion passes on, 0 to 1.
    pub strength: f32,
    pub serpentine: bool,
    /// Seeds the k-means++ start of the sub-palette search (NES, Game Boy Color).
    pub seed: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            space: Space::Oklab,
            dither: Dither::Diffusion,
            strength: 1.0,
            serpentine: true,
            seed: 0,
        }
    }
}

/// The machine data behind a result, as the hardware stores it, cells in raster order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attributes {
    /// One attribute byte per cell: FLASH (always 0), BRIGHT, PAPER (3 bits), INK (3 bits).
    ZxSpectrum { attributes: Vec<u8> },
    /// The universal background and four sub-palettes as NES color numbers, and the sub-palette
    /// of each 16×16 area.
    Nes {
        background: u8,
        palettes: [[u8; 3]; 4],
        areas: Vec<u8>,
    },
    /// Screen memory: the color of 1 bits in the high nibble, of 0 bits in the low one.
    C64Hires { screen: Vec<u8> },
    /// The background (`$D021`), screen memory (01 bits high, 10 bits low) and color memory (11
    /// bits).
    C64Multicolor {
        background: u8,
        screen: Vec<u8>,
        color: Vec<u8>,
    },
    /// Eight palettes of four colors in the machine's 15-bit format (red in the low bits), and the
    /// palette of each 8×8 tile.
    GameBoyColor { palettes: [[u16; 4]; 8], tiles: Vec<u8> },
    /// The page as 7-bit character codes, a row of `columns` bytes per character row: mosaic
    /// characters and the control codes that set colors.
    Teletext { page: Vec<u8> },
}

/// A result under a machine's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constrained {
    pub indices: Plane<u8>,
    pub palette: Palette,
    /// Cells across and down, and their size in output pixels.
    pub columns: u32,
    pub rows: u32,
    pub cell: [u32; 2],
    /// The palette indices each cell may show, cells in raster order.
    pub cell_colors: Vec<Vec<u8>>,
    pub attributes: Attributes,
}

impl Constrained {
    /// The cell holding output pixel `(x, y)`.
    pub fn cell_of(&self, x: u32, y: u32) -> usize {
        (y / self.cell[1]) as usize * self.columns as usize + (x / self.cell[0]) as usize
    }
}

/// The ZX Spectrum's 16 colors in hardware order: BRIGHT 0 then BRIGHT 1, each black, blue, red,
/// magenta, green, cyan, yellow, white (the `zx-spectrum` built-in, with black repeated).
pub fn spectrum_palette() -> Palette {
    let builtin = Palette::named("zx-spectrum").expect("built in");
    let colors = builtin.colors();
    let mut out = colors[..8].to_vec();
    out.push(Rgb8::BLACK);
    out.extend_from_slice(&colors[8..15]);
    Palette::new(out).expect("16 colors")
}

/// The palette a mode's indices refer to: the machine's colors, or for the Game Boy Color the
/// 32 colors of its 8 palettes, which the solver chooses.
pub fn mode_palette(mode: Mode) -> Option<Palette> {
    match mode {
        Mode::ZxSpectrum => Some(spectrum_palette()),
        Mode::Nes => Palette::named("nes").ok(),
        Mode::C64Hires | Mode::C64Multicolor => Palette::named("c64").ok(),
        Mode::Teletext => Palette::named("teletext").ok(),
        Mode::GameBoyColor => None,
    }
}

/// `input` (linear-light RGB planes of one size) under `mode`'s rules.
pub fn solve(
    input: [&Plane<f32>; 3],
    mode: Mode,
    options: &Options,
    cancel: &CancelToken,
) -> Result<Constrained, Error> {
    let (width, height) = (input[0].width(), input[0].height());
    if width == 0 || height == 0 {
        return Err(Error::NoPixels);
    }
    if mode == Mode::C64Multicolor {
        // Pixels are twice as wide: solve at half width with 4×8 cells, then double them.
        let narrow = input.map(halve);
        let mut result = attribute::c64_multicolor(&coords(&narrow.each_ref(), options.space), options, cancel)?;
        result.indices = Plane::from_fn(width, height, |x, y| result.indices.get(x / 2, y));
        result.cell = [8, 8];
        return Ok(result);
    }
    let coords = coords(&input, options.space);
    match mode {
        Mode::ZxSpectrum => attribute::spectrum(&coords, options, cancel),
        Mode::C64Hires => attribute::c64_hires(&coords, options, cancel),
        Mode::Nes => subpalette::nes(&coords, options, cancel),
        Mode::GameBoyColor => subpalette::gbc(&coords, options, cancel),
        Mode::Teletext => teletext::teletext(&coords, options, cancel),
        Mode::C64Multicolor => unreachable!("solved above"),
    }
}

/// Pairs of columns averaged, in linear light; an odd last column stays.
fn halve(plane: &Plane<f32>) -> Plane<f32> {
    let width = plane.width().div_ceil(2);
    Plane::from_fn(width, plane.height(), |x, y| {
        let row = plane.row(y);
        let (a, b) = (2 * x as usize, (2 * x as usize + 1).min(row.len() - 1));
        0.5 * (row[a] + row[b])
    })
}

/// The input in `space`, clamped to sRGB's gamut first.
fn coords(input: &[&Plane<f32>; 3], space: Space) -> [Plane<f32>; 3] {
    let (width, height) = (input[0].width(), input[0].height());
    let mut out = [0, 1, 2].map(|_| Plane::new(width, height, 0.0f32));
    for y in 0..height {
        let rows = input.map(|p| p.row(y));
        for x in 0..width as usize {
            let c = space.color(rows.map(|r| r[x].clamp(0.0, 1.0)));
            for k in 0..3 {
                out[k].row_mut(y)[x] = c[k];
            }
        }
    }
    out
}

/// Palette colors in `space`.
fn palette_coords(palette: &Palette, space: Space) -> Vec<[f32; 3]> {
    palette.colors().iter().map(|c| space.color(c.linear())).collect()
}

/// `f` for each of `n` cells, in parallel bands of cells when the `parallel` feature is on; every
/// cell is independent, so the result does not depend on the thread count.
fn per_cell<T: Send + Default>(
    n: usize,
    cancel: &CancelToken,
    f: impl Fn(usize) -> T + Sync + Send,
) -> Result<Vec<T>, Cancelled> {
    let mut out: Vec<T> = (0..n).map(|_| T::default()).collect();
    try_for_each_band(&mut out, 1, 8, |first, band| {
        cancel.check()?;
        for (k, slot) in band.iter_mut().enumerate() {
            *slot = f(first + k);
        }
        Ok(())
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests;
