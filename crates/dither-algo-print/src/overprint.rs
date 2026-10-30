//! What printed plates look like together: inks multiplied over paper, each plate shifted by its
//! misregistration and thinned by seeded ink grain.

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Plane, hash};

use crate::{Error, InkSet};

/// One plate of an overprint.
#[derive(Debug, Clone, Copy)]
pub struct Layer<'a> {
    /// Ink coverage, `0..=1`; screened plates are 0 or 1.
    pub coverage: &'a Plane<f32>,
    /// Misregistration in pixels: where the plate lands relative to the page. Fractions blend.
    pub offset: [f32; 2],
}

/// Uneven ink: mottled coverage, as Riso and screen prints show in solids.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grain {
    /// How much coverage the thinnest spots lose, `0..=1`; 0 for none.
    pub amount: f32,
    /// The size of the mottle in pixels.
    pub scale: f32,
    pub seed: u64,
}

impl Default for Grain {
    fn default() -> Self {
        Self {
            amount: 0.0,
            scale: 2.0,
            seed: 0,
        }
    }
}

/// Smooth value noise in `0..=1`: hashed lattice values every `scale` pixels, blended by smoothstep.
fn value_noise(seed: u64, x: u32, y: u32, scale: f32) -> f32 {
    let fx = (x as f32 + 0.5) / scale;
    let fy = (y as f32 + 0.5) / scale;
    let (ix, iy) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - ix, fy - iy);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let (ix, iy) = (ix as u32, iy as u32);
    let at = |dx: u32, dy: u32| hash::to_unit(hash::coord(seed, ix.wrapping_add(dx), iy.wrapping_add(dy), 0));
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sy
}

/// Bilinear sample at a pixel position; outside the plane is no ink.
fn sample(plane: &Plane<f32>, x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (w, h) = (i64::from(plane.width()), i64::from(plane.height()));
    let at = |dx: i64, dy: i64| {
        let (px, py) = (ix as i64 + dx, iy as i64 + dy);
        if px < 0 || py < 0 || px >= w || py >= h {
            0.0
        } else {
            plane.get(px as u32, py as u32)
        }
    };
    let top = if fx == 0.0 {
        at(0, 0)
    } else {
        at(0, 0) + (at(1, 0) - at(0, 0)) * fx
    };
    if fy == 0.0 {
        return top;
    }
    let bottom = if fx == 0.0 {
        at(0, 1)
    } else {
        at(0, 1) + (at(1, 1) - at(0, 1)) * fx
    };
    top + (bottom - top) * fy
}

/// Prints `layers` with `inks` (one ink per layer, in order) at `size`, and returns linear-light
/// red, green and blue planes. Grain draws its noise from `grain.seed` and the plate number.
pub fn overprint(
    inks: &InkSet,
    layers: &[Layer<'_>],
    size: (u32, u32),
    grain: Grain,
    cancel: &CancelToken,
) -> Result<[Plane<f32>; 3], Error> {
    if layers.len() != inks.len() {
        return Err(Error::invalid(format!(
            "{} plates for {} inks",
            layers.len(),
            inks.len()
        )));
    }
    let (w, h) = size;
    let width = w as usize;
    let amount = grain.amount.clamp(0.0, 1.0);
    let scale = grain.scale.max(0.5);
    let seeds: Vec<u64> = (0..layers.len()).map(|i| hash::derive(grain.seed, i as u64)).collect();
    let mut packed = vec![[0.0f32; 3]; width * h as usize];
    try_for_each_band(&mut packed, width, BAND_ROWS, |first, band| {
        cancel.check()?;
        let mut coverage = [0.0f32; crate::MAX_INKS];
        for (i, row) in band.chunks_mut(width).enumerate() {
            let y = (first + i) as u32;
            for (x, out) in row.iter_mut().enumerate() {
                let x = x as u32;
                for (k, layer) in layers.iter().enumerate() {
                    let [dx, dy] = layer.offset;
                    let mut c = sample(layer.coverage, x as f32 - dx, y as f32 - dy);
                    if amount > 0.0 && c > 0.0 {
                        c *= 1.0 - amount * value_noise(seeds[k], x, y, scale);
                    }
                    coverage[k] = c;
                }
                *out = inks.mix(&coverage[..layers.len()]);
            }
        }
        Ok::<(), dither_base::Cancelled>(())
    })?;
    Ok(std::array::from_fn(|c| {
        Plane::from_vec(w, h, packed.iter().map(|p| p[c]).collect()).expect("same size")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_inks_multiply_over_paper() {
        let paper = [0.9, 0.85, 0.8];
        let inks = InkSet::new(paper, &[[0.0, 0.85, 0.8], [0.9, 0.85, 0.0]]).unwrap();
        let full = Plane::new(4, 4, 1.0);
        let none = Plane::new(4, 4, 0.0);
        let layers = [
            Layer {
                coverage: &full,
                offset: [0.0, 0.0],
            },
            Layer {
                coverage: &none,
                offset: [0.0, 0.0],
            },
        ];
        let [r, g, b] = overprint(&inks, &layers, (4, 4), Grain::default(), &CancelToken::never()).unwrap();
        assert!(r.get(1, 1).abs() < 1e-6);
        assert!((g.get(1, 1) - 0.85).abs() < 1e-6 && (b.get(1, 1) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn offsets_move_plates_and_grain_is_seeded() {
        let inks = InkSet::new([1.0; 3], &[[0.0; 3]]).unwrap();
        let dot = Plane::from_fn(8, 8, |x, y| f32::from(u8::from(x == 2 && y == 2)));
        let shifted = [Layer {
            coverage: &dot,
            offset: [3.0, 1.0],
        }];
        let [r, ..] = overprint(&inks, &shifted, (8, 8), Grain::default(), &CancelToken::never()).unwrap();
        assert_eq!(r.get(5, 3), 0.0);
        assert_eq!(r.get(2, 2), 1.0);

        let solid = Plane::new(16, 16, 1.0);
        let layer = [Layer {
            coverage: &solid,
            offset: [0.0, 0.0],
        }];
        let grain = |seed| Grain {
            amount: 0.5,
            scale: 2.0,
            seed,
        };
        let run = |seed| overprint(&inks, &layer, (16, 16), grain(seed), &CancelToken::never()).unwrap();
        assert_eq!(run(1)[0], run(1)[0]);
        assert_ne!(run(1)[0], run(2)[0]);
        assert!(run(1)[0].as_slice().iter().any(|&v| v > 0.05));
    }
}
