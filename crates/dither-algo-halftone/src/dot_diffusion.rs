//! Knuth's dot diffusion ("Digital Halftones by Dot Diffusion", ACM Transactions on Graphics, 1987).
//!
//! A class matrix tiles the image. Pixels are quantized class by class, and each passes its error
//! only to neighbours of a higher class, which are still to come. Pixels of one class are never
//! neighbours (the matrix repeats every 8 pixels), so a whole class runs in parallel, and every
//! pixel receives its errors in class order whatever the thread count.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Cancelled, Plane};

use crate::quant::{Atomic, Quantizer, Sample, atomics};

/// Knuth's 8×8 class matrix (Knuth 1987, Figure 2), as transcribed in libdither (BSD-2-Clause,
/// Robert Kist). Two clustered dots per tile, so the result looks like a fine halftone screen.
pub const KNUTH: [[u8; 8]; 8] = [
    [34, 48, 40, 32, 29, 15, 23, 31],
    [42, 58, 56, 53, 21, 5, 7, 10],
    [50, 62, 61, 45, 13, 1, 2, 18],
    [38, 46, 54, 37, 25, 17, 9, 26],
    [28, 14, 22, 30, 35, 49, 41, 33],
    [20, 4, 6, 11, 43, 59, 57, 52],
    [12, 0, 3, 19, 51, 63, 60, 44],
    [24, 16, 8, 27, 39, 47, 55, 36],
];

/// Dot diffusion.
#[derive(Debug, Clone, PartialEq)]
pub struct DotDiffusion {
    /// Classes for an 8×8 tile, a permutation of `0..64`.
    pub classes: [[u8; 8]; 8],
    /// Scales the error passed on.
    pub strength: f32,
}

impl Default for DotDiffusion {
    fn default() -> Self {
        Self {
            classes: KNUTH,
            strength: 1.0,
        }
    }
}

/// Knuth weighs orthogonal neighbours twice as much as diagonal ones.
const NEIGHBOURS: [(i32, i32, f32); 8] = [
    (-1, -1, 1.0),
    (0, -1, 2.0),
    (1, -1, 1.0),
    (-1, 0, 2.0),
    (1, 0, 2.0),
    (-1, 1, 1.0),
    (0, 1, 2.0),
    (1, 1, 1.0),
];

/// Rows per band: whole tiles, so a band holds whole cells of every class.
const BAND: usize = 16;

pub(crate) fn scan<Q: Quantizer>(
    q: &Q,
    width: u32,
    height: u32,
    d: &DotDiffusion,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let (w, h) = (width as usize, height as usize);
    // Error waiting at each pixel. Within one class each pixel is written by at most one
    // neighbour (same-class pixels are 8 apart), and classes are separated by the end of a
    // parallel loop.
    let pending = atomics(w * h * <Q::S as Sample>::LANES);
    let mut out = Plane::new(width, height, 0u8);
    let class = |x: usize, y: usize| d.classes[y % 8][x % 8];
    let mut position = [(0usize, 0usize); 64];
    for (y, row) in d.classes.iter().enumerate() {
        for (x, &c) in row.iter().enumerate() {
            position[usize::from(c) % 64] = (x, y);
        }
    }
    for k in 0..64u8 {
        cancel.check()?;
        let (cx, cy) = position[usize::from(k)];
        try_for_each_band(out.as_mut_slice(), w.max(1), BAND, |first, band| {
            let mut ring = Atomic(&pending);
            for (i, row) in band.chunks_mut(w).enumerate() {
                let y = first + i;
                if y % 8 != cy {
                    continue;
                }
                for x in (cx..w).step_by(8) {
                    let at = y * w + x;
                    let value = q.input(x, y as u32).add(Q::S::load(&ring, at));
                    let (index, c) = q.pick(value);
                    row[x] = index;
                    let e = value.sub(c).scaled(d.strength);
                    let mut total = 0.0;
                    let mut later = [None; 8];
                    for (slot, &(dx, dy, weight)) in later.iter_mut().zip(&NEIGHBOURS) {
                        let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        let (nx, ny) = (nx as usize, ny as usize);
                        if class(nx, ny) > k {
                            total += weight;
                            *slot = Some((ny * w + nx, weight));
                        }
                    }
                    // A "baron" has no later neighbour and keeps its error.
                    if total > 0.0 {
                        for (target, weight) in later.into_iter().flatten() {
                            e.scaled(weight / total).add_to(&mut ring, target);
                        }
                    }
                }
            }
            Ok::<(), Cancelled>(())
        })?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneRamp;
    use crate::quant::Tones;
    use dither_color::{Palette, Space};

    #[test]
    fn knuth_is_a_permutation_with_classes_apart() {
        let mut seen = [false; 64];
        for row in KNUTH {
            for c in row {
                assert!(!std::mem::replace(&mut seen[usize::from(c)], true));
            }
        }
    }

    #[test]
    fn keeps_tones_and_ignores_threads() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let input = Plane::from_fn(77, 45, |x, y| ((x * 3 + y * 5) % 40) as f32 / 39.0);
        let q = Tones {
            input: &input,
            ramp: &ramp,
        };
        let run = || scan(&q, 77, 45, &DotDiffusion::default(), &CancelToken::never()).unwrap();
        let pool = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        let one = pool(1).install(run);
        assert_eq!(one, pool(4).install(run));
        let flat = Plane::new(64, 64, 0.3f32);
        let q = Tones {
            input: &flat,
            ramp: &ramp,
        };
        let out = scan(&q, 64, 64, &DotDiffusion::default(), &CancelToken::never()).unwrap();
        let mean = out.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
        assert!((mean - 0.3).abs() < 0.03, "{mean}");
    }
}
