//! Direct binary search (Analoui & Allebach, 1992): start from a halftone and keep making the
//! change, toggling a pixel or swapping it with a neighbour, that most lowers the error the eye
//! sees, until no change helps.
//!
//! The eye is a Gaussian blur `p` of standard deviation `σ` pixels. The perceived error is
//! `E = Σ ((h − g) ∗ p)²` for halftone `h` and input `g`; with `c_pp`, the autocorrelation of `p`
//! (a Gaussian of `σ√2`), and `c_pe = c_pp ∗ (h − g)`, changing pixel `m` by `a` changes `E` by
//! `a² c_pp(0) + 2a c_pe(m)`, and swapping `m` and `n` (changes `a` and `−a`) by
//! `2a² (c_pp(0) − c_pp(m − n)) + 2a (c_pe(m) − c_pe(n))` (Lieberman & Allebach's efficient
//! form). Each accepted change updates `c_pe` around it, so a pass costs about one table lookup a
//! pixel plus a window per change.
//!
//! Multi-level ramps work the same way, toggling to the level above or below.

use dither_base::{CancelToken, Cancelled, Plane, hash};

use crate::ToneRamp;
use crate::tone::code;

/// Direct binary search.
#[derive(Debug, Clone, PartialEq)]
pub struct Dbs {
    /// The eye's blur in pixels: about 1 for small prints held far, 2 or more up close.
    pub sigma: f32,
    /// The most passes over the image; DBS stops sooner once a pass changes nothing.
    pub passes: u32,
    /// Try swapping with the 8 neighbours as well as toggling, which keeps the tone while
    /// moving dots: slower, and cleaner.
    pub swaps: bool,
    /// The white-noise halftone it starts from.
    pub seed: u64,
}

impl Default for Dbs {
    fn default() -> Self {
        Self {
            sigma: 1.3,
            passes: 12,
            swaps: true,
            seed: 0,
        }
    }
}

/// `c_pp` on a square window, and its centre.
struct Autocorrelation {
    radius: i32,
    side: usize,
    table: Vec<f32>,
    /// The 1-D factor, `c_pp(dx, dy) = row[dx] · row[dy]`.
    row: Vec<f32>,
}

impl Autocorrelation {
    fn new(sigma: f32) -> Self {
        let sigma = sigma.max(0.3);
        // A Gaussian of σ√2: exp(−d² / (4σ²)), out to 3 of its deviations.
        let radius = (3.0 * sigma * core::f32::consts::SQRT_2).ceil().max(1.0) as i32;
        let row: Vec<f32> = (-radius..=radius)
            .map(|d| libm::expf(-((d * d) as f32) / (4.0 * sigma * sigma)))
            .collect();
        let side = row.len();
        let mut table = vec![0f32; side * side];
        for (j, &ry) in row.iter().enumerate() {
            for (i, &rx) in row.iter().enumerate() {
                table[j * side + i] = rx * ry;
            }
        }
        Self {
            radius,
            side,
            table,
            row,
        }
    }

    #[inline]
    fn at(&self, dx: i32, dy: i32) -> f32 {
        if dx.abs() > self.radius || dy.abs() > self.radius {
            return 0.0;
        }
        self.table[(dy + self.radius) as usize * self.side + (dx + self.radius) as usize]
    }
}

/// The state of a search.
struct Search<'a> {
    width: i32,
    height: i32,
    ramp: &'a ToneRamp,
    levels: Vec<u8>,
    /// `c_pe`, the error as the eye sees it, correlated once more with the eye.
    cpe: Vec<f32>,
    cpp: Autocorrelation,
}

impl Search<'_> {
    /// Adds `a · c_pp(· − (x, y))` to `c_pe`.
    fn spread(&mut self, x: i32, y: i32, a: f32) {
        let r = self.cpp.radius;
        for dy in -r..=r {
            let yy = y + dy;
            if yy < 0 || yy >= self.height {
                continue;
            }
            let row = (dy + r) as usize * self.cpp.side;
            for dx in -r..=r {
                let xx = x + dx;
                if xx < 0 || xx >= self.width {
                    continue;
                }
                self.cpe[(yy * self.width + xx) as usize] += a * self.cpp.table[row + (dx + r) as usize];
            }
        }
    }

    fn tone(&self, level: u8) -> f32 {
        self.ramp.tone(usize::from(level))
    }

    /// One pass in raster order. The number of changes made.
    fn pass(&mut self, swaps: bool, cancel: &CancelToken) -> Result<u64, Cancelled> {
        const NEIGHBOURS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
        let c0 = self.cpp.at(0, 0);
        let last = (self.ramp.len() - 1) as u8;
        let mut changes = 0;
        for y in 0..self.height {
            if y % 16 == 0 {
                cancel.check()?;
            }
            for x in 0..self.width {
                let m = (y * self.width + x) as usize;
                let level = self.levels[m];
                let here = self.tone(level);
                let cpe = self.cpe[m];
                // (ΔE, new level here, the swap's other pixel).
                let mut best: (f32, u8, Option<(usize, i32, i32)>) = (0.0, level, None);
                let below = level.checked_sub(1);
                let above = (level < last).then_some(level + 1);
                for to in [below, above].into_iter().flatten() {
                    let a = self.tone(to) - here;
                    let delta = a * a * c0 + 2.0 * a * cpe;
                    if delta < best.0 {
                        best = (delta, to, None);
                    }
                }
                if swaps {
                    for (dx, dy) in NEIGHBOURS {
                        let (nx, ny) = (x + dx, y + dy);
                        if nx < 0 || ny < 0 || nx >= self.width || ny >= self.height {
                            continue;
                        }
                        let n = (ny * self.width + nx) as usize;
                        let other = self.levels[n];
                        if other == level {
                            continue;
                        }
                        let a = self.tone(other) - here;
                        let delta = 2.0 * a * a * (c0 - self.cpp.at(dx, dy)) + 2.0 * a * (cpe - self.cpe[n]);
                        if delta < best.0 {
                            best = (delta, other, Some((n, nx, ny)));
                        }
                    }
                }
                let (delta, to, swap) = best;
                if delta >= 0.0 {
                    continue;
                }
                let a = self.tone(to) - here;
                self.levels[m] = to;
                self.spread(x, y, a);
                if let Some((n, nx, ny)) = swap {
                    self.levels[n] = level;
                    self.spread(nx, ny, -a);
                }
                changes += 1;
            }
        }
        Ok(changes)
    }

    fn indices(&self) -> Plane<u8> {
        let data = self
            .levels
            .iter()
            .map(|&l| self.ramp.palette_index(usize::from(l)))
            .collect();
        Plane::from_vec(self.width as u32, self.height as u32, data).expect("same size")
    }
}

/// Halftones `input` against `ramp` by direct binary search. After each pass, `progress` gets the
/// pass number (from 1) and the halftone so far, as palette indices, and can stop the search by
/// returning `false`.
pub fn dbs(
    input: &Plane<f32>,
    ramp: &ToneRamp,
    d: &Dbs,
    mut progress: impl FnMut(u32, &Plane<u8>) -> bool,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let (w, h) = (input.width(), input.height());
    let last = ramp.len() - 1;
    // The start: white-noise thresholds between the two levels around each tone.
    let levels: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (level, fraction) = ramp.locate(code(input.get(x, y)));
            let t = hash::to_u16(hash::coord(d.seed, x, y, 0));
            (level + usize::from(fraction > t)).min(last) as u8
        })
        .collect();
    let cpp = Autocorrelation::new(d.sigma);
    // c_pe = c_pp ∗ e, by rows and then by columns (c_pp is separable), in a fixed order.
    let error: Vec<f32> = levels
        .iter()
        .zip(input.as_slice())
        .map(|(&l, &g)| ramp.tone(usize::from(l)) - g)
        .collect();
    let (wi, hi, r) = (w as i32, h as i32, cpp.radius);
    let mut across = vec![0f32; error.len()];
    for y in 0..hi {
        for x in 0..wi {
            let mut sum = 0f32;
            for dx in -r..=r {
                let xx = x + dx;
                if (0..wi).contains(&xx) {
                    sum += cpp.row[(dx + r) as usize] * error[(y * wi + xx) as usize];
                }
            }
            across[(y * wi + x) as usize] = sum;
        }
    }
    let mut cpe = vec![0f32; error.len()];
    for y in 0..hi {
        for x in 0..wi {
            let mut sum = 0f32;
            for dy in -r..=r {
                let yy = y + dy;
                if (0..hi).contains(&yy) {
                    sum += cpp.row[(dy + r) as usize] * across[(yy * wi + x) as usize];
                }
            }
            cpe[(y * wi + x) as usize] = sum;
        }
    }
    let mut search = Search {
        width: wi,
        height: hi,
        ramp,
        levels,
        cpe,
        cpp,
    };
    if last == 0 {
        return Ok(search.indices());
    }
    for pass in 1..=d.passes {
        let changes = search.pass(d.swaps, cancel)?;
        if changes == 0 || !progress(pass, &search.indices()) {
            break;
        }
    }
    Ok(search.indices())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_color::{Palette, Space};

    /// The perceived error, computed directly.
    fn perceived(out: &Plane<u8>, input: &Plane<f32>, ramp: &ToneRamp, sigma: f32) -> f64 {
        let r = (3.0 * sigma).ceil() as i32;
        let g: Vec<f32> = (-r..=r)
            .map(|d| libm::expf(-((d * d) as f32) / (2.0 * sigma * sigma)))
            .collect();
        let (w, h) = (input.width() as i32, input.height() as i32);
        let tone_of = |i: u8| {
            (0..ramp.len())
                .find(|&l| ramp.palette_index(l) == i)
                .map(|l| ramp.tone(l))
                .unwrap()
        };
        let mut total = 0f64;
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0f32;
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (xx, yy) = (x + dx, y + dy);
                        if (0..w).contains(&xx) && (0..h).contains(&yy) {
                            let e = tone_of(out.get(xx as u32, yy as u32)) - input.get(xx as u32, yy as u32);
                            sum += g[(dx + r) as usize] * g[(dy + r) as usize] * e;
                        }
                    }
                }
                total += f64::from(sum * sum);
            }
        }
        total
    }

    #[test]
    fn every_pass_lowers_the_perceived_error() {
        let input = Plane::from_fn(32, 32, |x, y| ((x + 2 * y) % 40) as f32 / 40.0);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let d = Dbs::default();
        let mut errors = vec![];
        let out = dbs(
            &input,
            &ramp,
            &d,
            |_, partial| {
                errors.push(perceived(partial, &input, &ramp, d.sigma));
                true
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert!(errors.len() >= 2);
        assert!(errors.windows(2).all(|w| w[1] < w[0]), "{errors:?}");
        let start = dbs(
            &input,
            &ramp,
            &Dbs { passes: 0, ..d.clone() },
            |_, _| true,
            &CancelToken::never(),
        )
        .unwrap();
        assert!(perceived(&out, &input, &ramp, d.sigma) < perceived(&start, &input, &ramp, d.sigma) * 0.5);
    }

    #[test]
    fn flat_gray_keeps_its_tone() {
        let input = Plane::new(48, 48, 0.25f32);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let out = dbs(&input, &ramp, &Dbs::default(), |_, _| true, &CancelToken::never()).unwrap();
        let mean = out.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
        assert!((mean - 0.25).abs() < 0.02, "{mean}");
    }

    #[test]
    fn the_seed_decides_the_result() {
        let input = Plane::from_fn(24, 24, |x, _| x as f32 / 23.0);
        let ramp = ToneRamp::new(&Palette::gray(3), Space::Srgb);
        let run = |seed| {
            dbs(
                &input,
                &ramp,
                &Dbs { seed, ..Dbs::default() },
                |_, _| true,
                &CancelToken::never(),
            )
            .unwrap()
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
    }

    #[test]
    fn progress_can_stop_the_search() {
        let input = Plane::new(16, 16, 0.5f32);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let mut calls = 0;
        dbs(
            &input,
            &ramp,
            &Dbs::default(),
            |_, _| {
                calls += 1;
                false
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(calls, 1);
    }
}
