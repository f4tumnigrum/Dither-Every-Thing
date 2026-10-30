//! Ordered dithering for any palette. Bayer-style thresholds only suit evenly spaced levels; here
//! each color first becomes a *plan*, a list of palette colors that mixes to it, and the threshold
//! map picks the plan's entry at each pixel. Plans depend only on the color, so the result is
//! tileable and stable over time like any ordered method.
//!
//! - **Yliluoma 1**: the best mix of two colors, judged by how close the mix is and how far apart
//!   the two colors are (Joel Yliluoma, *Arbitrary-palette positional dithering algorithm*).
//! - **Yliluoma 2**: plans of any number of colors, grown greedily by trying 1, 2, 4… more copies of
//!   each color; the plan is then sorted by luminance so the map lights up evenly.
//! - **Knoll** (Thomas Knoll's pattern dithering): each candidate is the nearest color to the input
//!   plus the error so far, times a multiplier. Adobe's patent on it, US6606166, expired in 2019.
//!
//! Mixing happens in the space of the input: linear light gives the mixes the eye sees on a
//! display, sRGB the mixes most pixel-art tools show.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::{Nearest, Space, luminance};

use crate::map::MapRun;
use crate::{Mask, Quantize};

/// How a color becomes a plan of palette colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mixing {
    /// Two colors in the ratio that mixes closest to the input. The ratio is solved exactly rather
    /// than searched.
    Yliluoma1,
    /// Plans of several colors, grown greedily (Yliluoma's improved algorithm 2).
    Yliluoma2,
    /// Knoll's candidates: `multiplier` scales the error carried between them, usually 0.5 to 1.
    Knoll { multiplier: f32 },
}

/// Ordered dithering for arbitrary palettes.
#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    pub mixing: Mixing,
    /// Picks an entry of the plan at each pixel: a threshold `t` takes entry `t · size / 65536`.
    pub mask: Mask,
    /// Entries per plan, `2..=256`: the finest mix. Match the map's cell count (64 for Bayer 8×8).
    pub size: u32,
}

/// Squared distance.
#[inline]
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    x * x + y * y + z * z
}

/// Steps of the color key per unit: inputs are rounded to 1/255 before planning, which keeps the
/// result a function of the color alone while letting equal colors share a plan.
const KEY_STEPS: f32 = 255.0;

fn key([a, b, c]: [f32; 3]) -> (u64, [f32; 3]) {
    let q = |v: f32| (v * KEY_STEPS).round().clamp(-32767.0, 32767.0) as i32;
    let (qa, qb, qc) = (q(a), q(b), q(c));
    let bits = |q: i32| u64::from((q + 32768) as u16);
    let snapped = [qa as f32 / KEY_STEPS, qb as f32 / KEY_STEPS, qc as f32 / KEY_STEPS];
    (bits(qa) << 32 | bits(qb) << 16 | bits(qc), snapped)
}

/// A multiplicative hash for the plan cache: the keys are small integers, which SipHash is slow for.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// The palette as the planner sees it.
struct Planner<'a> {
    coords: Vec<[f32; 3]>,
    /// Each color's place in luminance order, darkest first; ties keep palette order.
    rank: Vec<u16>,
    nearest: Nearest,
    mix: &'a Mix,
    size: usize,
}

impl<'a> Planner<'a> {
    fn new(coords: Vec<[f32; 3]>, luma: &[f32], mix: &'a Mix, space: Space) -> Self {
        let mut by_luma: Vec<u8> = (0..coords.len() as u8).collect();
        by_luma.sort_by(|&a, &b| luma[usize::from(a)].total_cmp(&luma[usize::from(b)]).then(a.cmp(&b)));
        let mut rank = vec![0u16; coords.len()];
        for (r, &i) in by_luma.iter().enumerate() {
            rank[usize::from(i)] = r as u16;
        }
        Self {
            nearest: Nearest::from_coords(space, coords.clone()),
            coords,
            rank,
            mix,
            size: mix.size.clamp(2, 256) as usize,
        }
    }

    /// Appends the plan for `x` to `out`: `size` palette positions (not yet mapped to indices).
    fn plan(&self, x: [f32; 3], out: &mut Vec<u8>) {
        match self.mix.mixing {
            Mixing::Yliluoma1 => self.yliluoma1(x, out),
            Mixing::Yliluoma2 => {
                let start = out.len();
                self.yliluoma2(x, out);
                self.sort(&mut out[start..]);
            }
            Mixing::Knoll { multiplier } => {
                let start = out.len();
                let mut error = [0f32; 3];
                for _ in 0..self.size {
                    let attempt = [
                        x[0] + error[0] * multiplier,
                        x[1] + error[1] * multiplier,
                        x[2] + error[2] * multiplier,
                    ];
                    let i = self.nearest.find(attempt);
                    let c = self.coords[i];
                    for k in 0..3 {
                        error[k] += x[k] - c[k];
                    }
                    out.push(i as u8);
                }
                self.sort(&mut out[start..]);
            }
        }
    }

    /// Sorts a plan darkest first, so low thresholds take dark colors.
    fn sort(&self, plan: &mut [u8]) {
        plan.sort_unstable_by_key(|&i| self.rank[usize::from(i)]);
    }

    fn yliluoma1(&self, x: [f32; 3], out: &mut Vec<u8>) {
        let n = self.size as u32;
        let steps = n as f32;
        // (penalty, first, second, entries of the second).
        let mut best = (f32::INFINITY, 0usize, 0usize, 0u32);
        for (i, &a) in self.coords.iter().enumerate() {
            let alone = distance(x, a);
            if alone < best.0 {
                best = (alone, i, i, 0);
            }
            for (j, &b) in self.coords.iter().enumerate().skip(i + 1) {
                let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                if dd == 0.0 {
                    continue;
                }
                // penalty(s) = |x − a − s·d|² + 0.1·|d|²·(|s − ½| + ½): a parabola plus a V, so
                // convex; its minimum is the projection moved 0.05 towards ½.
                let along = ((x[0] - a[0]) * d[0] + (x[1] - a[1]) * d[1] + (x[2] - a[2]) * d[2]) / dd;
                let s = if along - 0.05 >= 0.5 {
                    along - 0.05
                } else if along + 0.05 <= 0.5 {
                    along + 0.05
                } else {
                    0.5
                };
                let low = (s * steps).floor().clamp(0.0, steps) as u32;
                for k in [low, (low + 1).min(n)] {
                    let r = k as f32 / steps;
                    let mix = [a[0] + d[0] * r, a[1] + d[1] * r, a[2] + d[2] * r];
                    let penalty = distance(x, mix) + dd * 0.1 * ((r - 0.5).abs() + 0.5);
                    if penalty < best.0 {
                        best = (penalty, i, j, k);
                    }
                }
            }
        }
        let (_, first, second, k) = best;
        // Thresholds below k / n take the second color.
        out.extend(std::iter::repeat_n(second as u8, k as usize));
        out.extend(std::iter::repeat_n(first as u8, self.size - k as usize));
    }

    fn yliluoma2(&self, x: [f32; 3], out: &mut Vec<u8>) {
        let mut so_far = [0f32; 3];
        let mut total = 0usize;
        while total < self.size {
            let most = total.max(1);
            let (mut best, mut chosen, mut amount) = (f32::INFINITY, 0usize, 1usize);
            for (i, &c) in self.coords.iter().enumerate() {
                let mut p = 1;
                while p <= most {
                    let t = (total + p) as f32;
                    let pf = p as f32;
                    let mean = [
                        (so_far[0] + c[0] * pf) / t,
                        (so_far[1] + c[1] * pf) / t,
                        (so_far[2] + c[2] * pf) / t,
                    ];
                    let penalty = distance(x, mean);
                    if penalty < best {
                        (best, chosen, amount) = (penalty, i, p);
                    }
                    p *= 2;
                }
            }
            let amount = amount.min(self.size - total);
            let c = self.coords[chosen];
            for k in 0..3 {
                so_far[k] += c[k] * amount as f32;
            }
            total += amount;
            out.extend(std::iter::repeat_n(chosen as u8, amount));
        }
    }
}

/// Dithers by [`Mix`]. `origin` places the input in the whole image, as for [`crate::dither`].
pub fn mix(
    quantize: Quantize<'_>,
    mix: &Mix,
    origin: [u32; 2],
    cancel: &CancelToken,
) -> Result<Plane<u8>, crate::Error> {
    let (width, height) = match quantize {
        Quantize::Tone { input, .. } => (input.width(), input.height()),
        Quantize::Color { input, .. } => {
            let [a, b, c] = input;
            if (b.width(), b.height()) != (a.width(), a.height()) || (c.width(), c.height()) != (a.width(), a.height())
            {
                return Err(crate::Error::Mismatch);
            }
            (a.width(), a.height())
        }
    };
    let (planner, indices): (Planner<'_>, Vec<u8>) = match quantize {
        Quantize::Tone { ramp, .. } => {
            let tones: Vec<f32> = (0..ramp.len()).map(|l| ramp.tone(l)).collect();
            let coords = tones.iter().map(|&t| [t; 3]).collect();
            let indices = (0..ramp.len()).map(|l| ramp.palette_index(l)).collect();
            (Planner::new(coords, &tones, mix, Space::Linear), indices)
        }
        Quantize::Color { nearest, .. } => {
            let space = nearest.space();
            let coords = nearest.coords().to_vec();
            let luma: Vec<f32> = coords.iter().map(|&c| luminance(space.linear(c))).collect();
            let indices = (0..coords.len() as u32).map(|i| i as u8).collect();
            (Planner::new(coords, &luma, mix, space), indices)
        }
    };
    let run = Run {
        quantize,
        planner: &planner,
        indices: &indices,
        width,
        height,
        origin,
        cancel,
    };
    Ok(mix.mask.with(run)?)
}

/// The loop over pixels for one threshold function.
struct Run<'a> {
    quantize: Quantize<'a>,
    planner: &'a Planner<'a>,
    /// Palette indices by plan entry.
    indices: &'a [u8],
    width: u32,
    height: u32,
    origin: [u32; 2],
    cancel: &'a CancelToken,
}

impl Run<'_> {
    #[inline]
    fn input(&self, x: usize, y: u32) -> [f32; 3] {
        match self.quantize {
            Quantize::Tone { input, .. } => [input.row(y)[x]; 3],
            Quantize::Color { input: [a, b, c], .. } => [a.row(y)[x], b.row(y)[x], c.row(y)[x]],
        }
    }
}

impl MapRun<Result<Plane<u8>, Cancelled>> for Run<'_> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> Result<Plane<u8>, Cancelled> {
        let size = self.planner.size;
        let width = (self.width as usize).max(1);
        let [ox, oy] = self.origin;
        let mut out = Plane::new(self.width, self.height, 0u8);
        try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
            self.cancel.check()?;
            // Plans by color key, for this band: bands never share, so threads never wait.
            let mut cache: HashMap<u64, u32, BuildHasherDefault<KeyHasher>> = HashMap::default();
            let mut plans: Vec<u8> = Vec::new();
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                for (x, out) in row.iter_mut().enumerate() {
                    let (k, snapped) = key(self.input(x, y));
                    let start = *cache.entry(k).or_insert_with(|| {
                        let start = plans.len() as u32;
                        self.planner.plan(snapped, &mut plans);
                        start
                    }) as usize;
                    let t = threshold((x as u32).wrapping_add(ox), y.wrapping_add(oy));
                    let slot = (usize::from(t) * size) >> 16;
                    *out = self.indices[usize::from(plans[start + slot])];
                }
            }
            Ok(())
        })?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, Matrix, ToneRamp};
    use dither_color::Palette;
    use std::sync::Arc;

    fn bayer8() -> Mask {
        Mask::Map(Map::Matrix(Arc::new(Matrix::bayer(3))))
    }

    fn mixes(mixing: Mixing) -> Mix {
        Mix {
            mixing,
            mask: bayer8(),
            size: 64,
        }
    }

    /// The mean color of an 8×8 tile of the result.
    fn tile_mean(out: &Plane<u8>, coords: &[[f32; 3]]) -> [f32; 3] {
        let mut sum = [0f32; 3];
        for y in 0..8 {
            for x in 0..8 {
                let c = coords[usize::from(out.get(x, y))];
                for k in 0..3 {
                    sum[k] += c[k] / 64.0;
                }
            }
        }
        sum
    }

    #[test]
    fn mixes_reproduce_colors_between_the_palette() {
        let palette = Palette::named("pico-8").unwrap();
        let nearest = Nearest::new(&palette, Space::Linear);
        // Colors inside the palette's hull, held flat over a tile.
        for color in [[0.3f32, 0.2, 0.1], [0.05, 0.4, 0.3], [0.6, 0.6, 0.6]] {
            let planes = color.map(|v| Plane::new(8, 8, v));
            let q = Quantize::Color {
                input: [&planes[0], &planes[1], &planes[2]],
                nearest: &nearest,
            };
            let plain = nearest.coords()[nearest.find(color)];
            for mixing in [Mixing::Yliluoma1, Mixing::Yliluoma2, Mixing::Knoll { multiplier: 1.0 }] {
                let out = mix(q, &mixes(mixing), [0, 0], &CancelToken::never()).unwrap();
                let mean = tile_mean(&out, nearest.coords());
                assert!(
                    distance(mean, color) <= distance(plain, color) + 1e-6,
                    "{mixing:?} {color:?}: {mean:?} no closer than {plain:?}"
                );
            }
        }
    }

    #[test]
    fn yliluoma_1_mixes_a_gray_exactly() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let input = Plane::new(8, 8, 0.4f32);
        let out = mix(
            Quantize::Tone {
                input: &input,
                ramp: &ramp,
            },
            &mixes(Mixing::Yliluoma1),
            [0, 0],
            &CancelToken::never(),
        )
        .unwrap();
        // The penalty for far-apart pairs pulls the ratio 0.05 towards a half: 0.45 of white, and
        // of 28.8 the convex penalty prefers 29 entries.
        let lit = out.as_slice().iter().filter(|&&i| i == 1).count();
        assert_eq!(lit, 29);
    }

    #[test]
    fn a_tile_matches_the_whole() {
        let palette = Palette::named("cga-1-high").unwrap();
        let nearest = Nearest::new(&palette, Space::Srgb);
        let planes: Vec<Plane<f32>> = (0..3)
            .map(|k| Plane::from_fn(40, 24, |x, y| ((x * (k + 3) + y * 5) % 37) as f32 / 36.0))
            .collect();
        let whole_q = Quantize::Color {
            input: [&planes[0], &planes[1], &planes[2]],
            nearest: &nearest,
        };
        let rect = dither_base::Rect::new(13, 7, 20, 11);
        let crops: Vec<Plane<f32>> = planes.iter().map(|p| p.crop(rect)).collect();
        let tile_q = Quantize::Color {
            input: [&crops[0], &crops[1], &crops[2]],
            nearest: &nearest,
        };
        for mixing in [Mixing::Yliluoma1, Mixing::Yliluoma2, Mixing::Knoll { multiplier: 0.5 }] {
            let m = mixes(mixing);
            let whole = mix(whole_q, &m, [0, 0], &CancelToken::never()).unwrap();
            let tile = mix(tile_q, &m, [13, 7], &CancelToken::never()).unwrap();
            assert_eq!(tile, whole.crop(rect), "{mixing:?}");
        }
    }
}
