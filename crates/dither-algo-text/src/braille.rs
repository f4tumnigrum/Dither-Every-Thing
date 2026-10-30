//! Braille art: an image dithered to one bit at 2×4 dots a cell, then packed (§9.4, §9.5).

use dither_base::{Bitmap1, CancelToken, Cell, CharGrid, Plane};
use dither_color::Rgb8;

use crate::Error;
use crate::color::rgb_u32;
use crate::mosaic::{braille, braille_bit};

/// How tones become dots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dither {
    /// A dot wherever the tone passes `threshold`.
    Threshold(f32),
    /// Floyd & Steinberg's error diffusion (1976), serpentine.
    FloydSteinberg,
    /// Atkinson's error diffusion (Apple, 1984), which passes on three quarters and keeps contrast.
    Atkinson,
}

/// Dots where the `tones` (`0..=1`, one per dot) are light, or dark when `invert`.
pub fn dither(tones: &Plane<f32>, method: Dither, invert: bool, cancel: &CancelToken) -> Result<Bitmap1, Error> {
    let (w, h) = (tones.width() as usize, tones.height() as usize);
    let mut bits = Bitmap1::new(w as u32, h as u32);
    let value = |v: f32| if invert { 1.0 - v } else { v };
    match method {
        Dither::Threshold(t) => {
            for y in 0..h {
                for x in 0..w {
                    bits.set(x as u32, y as u32, value(tones.get(x as u32, y as u32)) >= t);
                }
            }
        }
        Dither::FloydSteinberg | Dither::Atkinson => {
            let taps: &[(isize, usize, f32)] = match method {
                Dither::FloydSteinberg => &[
                    (1, 0, 7.0 / 16.0),
                    (-1, 1, 3.0 / 16.0),
                    (0, 1, 5.0 / 16.0),
                    (1, 1, 1.0 / 16.0),
                ],
                _ => &[
                    (1, 0, 0.125),
                    (2, 0, 0.125),
                    (-1, 1, 0.125),
                    (0, 1, 0.125),
                    (1, 1, 0.125),
                    (0, 2, 0.125),
                ],
            };
            let mut rows: Vec<Vec<f32>> = (0..3).map(|_| vec![0.0; w + 4]).collect();
            for y in 0..h {
                if y % 64 == 0 {
                    cancel.check()?;
                }
                let flip = y % 2 == 1 && method == Dither::FloydSteinberg;
                for i in 0..w {
                    let x = if flip { w - 1 - i } else { i };
                    let v = value(tones.get(x as u32, y as u32)) + rows[0][x + 2];
                    let on = v >= 0.5;
                    bits.set(x as u32, y as u32, on);
                    let e = v - if on { 1.0 } else { 0.0 };
                    for &(dx, dy, wgt) in taps {
                        let dx = if flip { -dx } else { dx };
                        let tx = x as isize + dx;
                        if tx >= 0 && (tx as usize) < w && y + dy < h {
                            rows[dy][tx as usize + 2] += e * wgt;
                        }
                    }
                }
                rows.rotate_left(1);
                rows[2].iter_mut().for_each(|v| *v = 0.0);
            }
        }
    }
    Ok(bits)
}

/// Packs `bits` into braille cells, 2×4 dots each; dots past the edge are off.
pub fn pack(bits: &Bitmap1, fg: Rgb8, bg: Rgb8, cell: (u32, u32), atlas: u64) -> CharGrid {
    let (cols, rows) = (bits.width().div_ceil(2).max(1), bits.height().div_ceil(4).max(1));
    let mut grid = CharGrid::new(cols, rows, cell, atlas);
    let (fg, bg) = (rgb_u32(fg), rgb_u32(bg));
    for row in 0..rows {
        for col in 0..cols {
            let mut v = 0u8;
            for dy in 0..4 {
                for dx in 0..2 {
                    let (x, y) = (col * 2 + dx, row * 4 + dy);
                    if x < bits.width() && y < bits.height() && bits.get(x, y) {
                        v |= braille_bit(dx, dy);
                    }
                }
            }
            grid.set(col, row, Cell::new(braille(v), fg, bg));
        }
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_by_the_table() {
        let mut bits = Bitmap1::new(3, 5);
        bits.set(0, 0, true);
        bits.set(1, 3, true);
        bits.set(2, 4, true);
        let grid = pack(&bits, Rgb8::WHITE, Rgb8::BLACK, (8, 16), 0);
        assert_eq!((grid.cols, grid.rows), (2, 2));
        assert_eq!(grid.get(0, 0).char(), '\u{2881}');
        assert_eq!(grid.get(1, 1).char(), '\u{2801}');
    }

    #[test]
    fn diffusion_keeps_the_mean() {
        let tones = Plane::new(64, 64, 0.3);
        for method in [Dither::FloydSteinberg, Dither::Atkinson] {
            let bits = dither(&tones, method, false, &CancelToken::never()).unwrap();
            let on = (0..64)
                .flat_map(|y| (0..64).map(move |x| (x, y)))
                .filter(|&(x, y)| bits.get(x, y))
                .count();
            let share = on as f32 / 4096.0;
            // Atkinson drops a quarter of the error, so it darkens midtones a little by design.
            let tolerance = if method == Dither::Atkinson { 0.07 } else { 0.02 };
            assert!((share - 0.3).abs() < tolerance, "{method:?} {share}");
        }
    }
}
