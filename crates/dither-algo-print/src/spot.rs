//! Spot-colour and Riso separation: how much of each of 2–4 inks reproduces a colour.
//!
//! Inks overprint subtractively. Each ink filters the light by its transmittance `t = ink / paper`
//! where it covers and not at all where it does not, so with coverages `c` the reflectance is
//! `paper · Π (1 − cᵢ (1 − tᵢ))` per channel: Murray–Davies for one ink, the Demichel product for
//! independent screens, and the multiply blend for continuous tones.
//!
//! Inverting that model is a bounded least-squares problem (`0 ≤ cᵢ ≤ 1`) in OKLab, solved by a
//! projected Levenberg–Marquardt iteration (Bertsekas, 1982, for the projection) with a small
//! penalty on total ink, which picks the leanest of several exact mixes when four inks give a
//! colour more than one way. Solving per pixel would be slow, so [`SpotLut`] solves once on a grid
//! over the sRGB cube and interpolates tetrahedrally.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::transfer::{linear_to_srgb_fast, srgb_to_linear};

use crate::{Error, oklab};

/// The most inks a separation takes.
pub const MAX_INKS: usize = 4;

/// The penalty per unit of ink, in squared OKLab units: costs about 2·10⁻⁴ ΔE where it matters.
const INK_PENALTY: f64 = 1e-4;
const ITERATIONS: usize = 80;

/// A paper and the inks printed on it.
#[derive(Debug, Clone, PartialEq)]
pub struct InkSet {
    paper: [f64; 3],
    /// `1 − t` per ink and channel.
    absorb: Vec<[f64; 3]>,
}

impl InkSet {
    /// `inks` are each ink printed solid on `paper`, in linear light, as a swatch measures them.
    pub fn new(paper: [f32; 3], inks: &[[f32; 3]]) -> Result<Self, Error> {
        if inks.is_empty() || inks.len() > MAX_INKS {
            return Err(Error::invalid(format!(
                "{} inks; separation takes 1 to {MAX_INKS}",
                inks.len()
            )));
        }
        let paper = paper.map(|v| f64::from(v).clamp(1e-4, 1.0));
        let absorb = inks
            .iter()
            .map(|ink| std::array::from_fn(|c| 1.0 - (f64::from(ink[c]) / paper[c]).clamp(0.0, 1.0)))
            .collect();
        Ok(Self { paper, absorb })
    }

    pub fn len(&self) -> usize {
        self.absorb.len()
    }

    /// Always false: an ink set has an ink.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn paper(&self) -> [f32; 3] {
        self.paper.map(|v| v as f32)
    }

    /// The colour of coverages `c` (missing inks count as 0), in linear light.
    pub fn mix(&self, c: &[f32]) -> [f32; 3] {
        let mut out = self.paper;
        for (a, &c) in self.absorb.iter().zip(c) {
            let c = f64::from(c.clamp(0.0, 1.0));
            for ch in 0..3 {
                out[ch] *= 1.0 - c * a[ch];
            }
        }
        out.map(|v| v as f32)
    }

    fn mix64(&self, c: &[f64; MAX_INKS]) -> [f64; 3] {
        let mut out = self.paper;
        for (a, &c) in self.absorb.iter().zip(c) {
            for ch in 0..3 {
                out[ch] *= 1.0 - c * a[ch];
            }
        }
        out
    }

    /// Squared OKLab error plus the ink penalty, and the residual.
    fn objective(&self, c: &[f64; MAX_INKS], target: [f64; 3]) -> (f64, [f64; 3]) {
        let lab = oklab::from_linear(self.mix64(c));
        let r = [lab[0] - target[0], lab[1] - target[1], lab[2] - target[2]];
        let ink: f64 = c[..self.len()].iter().sum();
        (r[0] * r[0] + r[1] * r[1] + r[2] * r[2] + INK_PENALTY * ink, r)
    }

    /// `d Lab / d c` as three rows of `MAX_INKS`.
    fn jacobian(&self, c: &[f64; MAX_INKS]) -> [[f64; MAX_INKS]; 3] {
        let rgb = self.mix64(c);
        let (_, lab) = oklab::with_jacobian(rgb);
        let mut d_rgb = [[0.0; MAX_INKS]; 3];
        for (i, a) in self.absorb.iter().enumerate() {
            for ch in 0..3 {
                let others: f64 = self
                    .absorb
                    .iter()
                    .zip(c)
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, (b, &cj))| 1.0 - cj * b[ch])
                    .product();
                d_rgb[ch][i] = -self.paper[ch] * a[ch] * others;
            }
        }
        let mut out = [[0.0; MAX_INKS]; 3];
        for (row, lab_row) in out.iter_mut().zip(&lab) {
            for (i, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|ch| lab_row[ch] * d_rgb[ch][i]).sum();
            }
        }
        out
    }

    /// Projected Levenberg–Marquardt from `start`.
    fn descend(&self, start: [f64; MAX_INKS], target: [f64; 3]) -> ([f64; MAX_INKS], f64) {
        let n = self.len();
        let mut c = start;
        let (mut e, mut r) = self.objective(&c, target);
        let mut damping = 1e-3;
        for _ in 0..ITERATIONS {
            let j = self.jacobian(&c);
            let mut gradient = [0.0; MAX_INKS];
            for (i, g) in gradient.iter_mut().enumerate().take(n) {
                *g = 2.0 * (j[0][i] * r[0] + j[1][i] * r[1] + j[2][i] * r[2]) + INK_PENALTY;
            }
            // Inks at a bound that the gradient pushes further out stay put this step.
            let free: [bool; MAX_INKS] = std::array::from_fn(|i| {
                i < n && !((c[i] <= 0.0 && gradient[i] > 0.0) || (c[i] >= 1.0 && gradient[i] < 0.0))
            });
            let mut h = [[0.0; MAX_INKS]; MAX_INKS];
            let mut rhs = [0.0; MAX_INKS];
            for p in 0..n {
                if !free[p] {
                    h[p][p] = 1.0;
                    continue;
                }
                for q in 0..n {
                    if free[q] {
                        h[p][q] = 2.0 * (j[0][p] * j[0][q] + j[1][p] * j[1][q] + j[2][p] * j[2][q]);
                    }
                }
                h[p][p] += damping;
                rhs[p] = -gradient[p];
            }
            let step = solve(h, rhs, n);
            let mut trial = c;
            for i in 0..n {
                trial[i] = (c[i] + step[i]).clamp(0.0, 1.0);
            }
            let (et, rt) = self.objective(&trial, target);
            if et < e {
                let gain = e - et;
                (c, e, r) = (trial, et, rt);
                damping = (damping * 0.3).max(1e-12);
                if gain < 1e-15 {
                    break;
                }
            } else {
                damping *= 10.0;
                if damping > 1e8 {
                    break;
                }
            }
        }
        (c, e)
    }

    /// The coverages that best reproduce a linear-light colour: exact for colours the inks can
    /// mix, the closest in OKLab for the rest. Missing inks are 0.
    pub fn solve(&self, rgb: [f32; 3]) -> [f32; MAX_INKS] {
        let target = oklab::from_linear(rgb.map(|v| f64::from(if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) })));
        let mut best = ([0.0; MAX_INKS], f64::INFINITY);
        for start in [0.0, 0.5] {
            let mut init = [0.0; MAX_INKS];
            init[..self.len()].fill(start);
            let found = self.descend(init, target);
            if found.1 < best.1 {
                best = found;
            }
        }
        best.0.map(|v| v as f32)
    }

    fn key(&self) -> Vec<u64> {
        self.paper
            .iter()
            .chain(self.absorb.iter().flatten())
            .map(|v| v.to_bits())
            .collect()
    }
}

/// Gaussian elimination with partial pivoting on the leading `n × n` block. Singular columns give 0.
fn solve(mut a: [[f64; MAX_INKS]; MAX_INKS], mut b: [f64; MAX_INKS], n: usize) -> [f64; MAX_INKS] {
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&p, &q| a[p][col].abs().total_cmp(&a[q][col].abs()).then(q.cmp(&p)))
            .unwrap_or(col);
        a.swap(col, pivot);
        b.swap(col, pivot);
        if a[col][col].abs() < 1e-300 {
            continue;
        }
        let (upper, lower) = a.split_at_mut(col + 1);
        let pivot = &upper[col];
        for (offset, row) in lower[..n - col - 1].iter_mut().enumerate() {
            let f = row[col] / pivot[col];
            for (v, p) in row[col..n].iter_mut().zip(&pivot[col..n]) {
                *v -= f * p;
            }
            b[col + 1 + offset] -= f * b[col];
        }
    }
    let mut x = [0.0; MAX_INKS];
    for row in (0..n).rev() {
        let mut v = b[row];
        for k in row + 1..n {
            v -= a[row][k] * x[k];
        }
        x[row] = if a[row][row].abs() < 1e-300 {
            0.0
        } else {
            v / a[row][row]
        };
    }
    x
}

/// Coverages solved on a `size³` grid over the sRGB cube, looked up by tetrahedral interpolation.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotLut {
    size: u32,
    inks: usize,
    /// Red fastest, then green, then blue.
    nodes: Vec<[f32; MAX_INKS]>,
}

type Cache = Mutex<HashMap<(Vec<u64>, u32), Arc<SpotLut>>>;

static CACHE: LazyLock<Cache> = LazyLock::new(Mutex::default);
const CACHE_LIMIT: usize = 8;

impl SpotLut {
    /// Solves every grid node. `size` is clamped to `2..=65`; 33 is usual.
    pub fn build(inks: &InkSet, size: u32, cancel: &CancelToken) -> Result<Self, Cancelled> {
        let size = size.clamp(2, 65);
        let level = |i: u32| srgb_to_linear(i as f32 / (size - 1) as f32);
        let mut nodes = vec![[0.0f32; MAX_INKS]; (size * size * size) as usize];
        // One band row is one red line; rows run over green, then blue.
        try_for_each_band(&mut nodes, size as usize, 4, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(size as usize).enumerate() {
                let gb = (first + i) as u32;
                let (g, b) = (gb % size, gb / size);
                for (r, out) in row.iter_mut().enumerate() {
                    *out = inks.solve([level(r as u32), level(g), level(b)]);
                }
            }
            Ok(())
        })?;
        Ok(Self {
            size,
            inks: inks.len(),
            nodes,
        })
    }

    /// [`SpotLut::build`], kept for the next call with the same inks and size.
    pub fn cached(inks: &InkSet, size: u32, cancel: &CancelToken) -> Result<Arc<Self>, Cancelled> {
        let key = (inks.key(), size.clamp(2, 65));
        if let Some(found) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(found.clone());
        }
        let lut = Arc::new(Self::build(inks, size, cancel)?);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, lut.clone());
        Ok(lut)
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn inks(&self) -> usize {
        self.inks
    }

    fn node(&self, r: usize, g: usize, b: usize) -> [f32; MAX_INKS] {
        let s = self.size as usize;
        self.nodes[(b * s + g) * s + r]
    }

    /// The coverages for a linear-light colour.
    pub fn lookup(&self, rgb: [f32; 3]) -> [f32; MAX_INKS] {
        let last = (self.size - 1) as f32;
        let mut base = [0usize; 3];
        let mut f = [0.0f32; 3];
        for c in 0..3 {
            let v = if rgb[c].is_nan() { 0.0 } else { rgb[c] };
            let x = linear_to_srgb_fast(v.clamp(0.0, 1.0)) * last;
            let i = (x as usize).min(self.size as usize - 2);
            base[c] = i;
            f[c] = x - i as f32;
        }
        let [r, g, b] = base;
        let at = |dr: usize, dg: usize, db: usize| self.node(r + dr, g + dg, b + db);
        let c000 = at(0, 0, 0);
        let c111 = at(1, 1, 1);
        let [fr, fg, fb] = f;
        // The tetrahedron of the unit cube that holds the point, by the order of its fractions.
        let (w, p1, p2) = if fr >= fg {
            if fg >= fb {
                ([fr, fg, fb], at(1, 0, 0), at(1, 1, 0))
            } else if fr >= fb {
                ([fr, fb, fg], at(1, 0, 0), at(1, 0, 1))
            } else {
                ([fb, fr, fg], at(0, 0, 1), at(1, 0, 1))
            }
        } else if fb > fg {
            ([fb, fg, fr], at(0, 0, 1), at(0, 1, 1))
        } else if fb > fr {
            ([fg, fb, fr], at(0, 1, 0), at(0, 1, 1))
        } else {
            ([fg, fr, fb], at(0, 1, 0), at(1, 1, 0))
        };
        std::array::from_fn(|i| c000[i] + w[0] * (p1[i] - c000[i]) + w[1] * (p2[i] - p1[i]) + w[2] * (c111[i] - p2[i]))
    }

    /// Separates three linear-light planes into one coverage plane per ink.
    pub fn separate(&self, rgb: [&Plane<f32>; 3], cancel: &CancelToken) -> Result<Vec<Plane<f32>>, Cancelled> {
        let (w, h) = (rgb[0].width(), rgb[0].height());
        let width = w as usize;
        let mut packed = vec![[0.0f32; MAX_INKS]; width * h as usize];
        try_for_each_band(&mut packed, width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                let (r, g, b) = (rgb[0].row(y), rgb[1].row(y), rgb[2].row(y));
                for (x, out) in row.iter_mut().enumerate() {
                    *out = self.lookup([r[x], g[x], b[x]]).map(|v| v.clamp(0.0, 1.0));
                }
            }
            Ok(())
        })?;
        Ok((0..self.inks)
            .map(|c| Plane::from_vec(w, h, packed.iter().map(|p| p[c]).collect()).expect("same size"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(a: [f32; 3], b: [f32; 3]) -> f64 {
        let (a, b) = (
            oklab::from_linear(a.map(f64::from)),
            oklab::from_linear(b.map(f64::from)),
        );
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    #[test]
    fn solving_a_mix_gives_its_colour_back() {
        let inks = InkSet::new([1.0, 1.0, 1.0], &[[0.0, 0.3, 0.8], [1.0, 0.1, 0.4], [1.0, 0.85, 0.0]]).unwrap();
        for c in [
            [0.2f32, 0.7, 0.1],
            [0.9, 0.0, 0.5],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.4, 0.4, 0.4],
        ] {
            let target = inks.mix(&c);
            let found = inks.solve(target);
            assert!(delta(inks.mix(&found), target) < 1e-3, "{c:?} → {found:?}");
        }
    }

    #[test]
    fn one_ink_is_murray_davies() {
        let inks = InkSet::new([1.0; 3], &[[0.0; 3]]).unwrap();
        let found = inks.solve([0.25; 3]);
        assert!((found[0] - 0.75).abs() < 1e-3, "{found:?}");
    }

    #[test]
    fn out_of_gamut_colours_stay_in_bounds() {
        let inks = InkSet::new([1.0; 3], &[[0.0, 0.4, 0.9], [1.0, 0.3, 0.6]]).unwrap();
        let found = inks.solve([0.0, 1.0, 0.0]);
        assert!(found.iter().all(|v| (0.0..=1.0).contains(v)), "{found:?}");
    }

    #[test]
    fn lookup_hits_the_nodes() {
        let inks = InkSet::new([1.0; 3], &[[0.0, 0.5, 1.0], [1.0, 0.2, 0.5]]).unwrap();
        let lut = SpotLut::build(&inks, 5, &CancelToken::never()).unwrap();
        let rgb = [srgb_to_linear(0.25), srgb_to_linear(0.5), srgb_to_linear(1.0)];
        let direct = inks.solve(rgb);
        let looked = lut.lookup(rgb);
        for i in 0..2 {
            assert!((direct[i] - looked[i]).abs() < 1e-3, "{direct:?} {looked:?}");
        }
    }

    #[test]
    fn rejects_too_many_inks() {
        assert!(InkSet::new([1.0; 3], &[[0.0; 3]; 5]).is_err());
        assert!(InkSet::new([1.0; 3], &[]).is_err());
    }
}
