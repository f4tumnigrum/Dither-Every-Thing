//! Fitting a glyph and its colours to the samples of a cell (§9.4, matcher 4).
//!
//! A cell's samples `pᵢ` are modelled as `αᵢ·F + (1 − αᵢ)·B`, with `αᵢ` the glyph's coverage. Per
//! channel the least-squares `F, B` solve
//!
//! ```text
//! ⎡ Σα²      Σα(1−α) ⎤ ⎡F⎤   ⎡ Σα·p     ⎤
//! ⎣ Σα(1−α)  Σ(1−α)² ⎦ ⎣B⎦ = ⎣ Σp − Σα·p ⎦
//! ```
//!
//! whose matrix depends on the glyph alone, so its inverse is computed once per glyph. A cell then
//! costs one dot product `Σα·p` per glyph and channel, and the residual is `Σp² − [F B]·rhs`.
//! Glyphs whose coverage is flat (blank, full, or even all over) fit a single colour.
//!
//! Glyphs are scored eight at a time from channel-major copies of their coverage, which compiles to
//! SIMD. The unconstrained residual is a lower bound of every constrained one (colours kept in
//! range, drawn from a palette), so candidates are refined best-first and the search stops as soon
//! as no remaining glyph can beat the best constrained fit found.

use crate::atlas::GlyphSet;
use crate::color::Choices;

pub(crate) const LANES: usize = 8;

/// Refinement gives up after this many candidates and keeps the best found.
const MAX_REFINE: usize = 16;

/// How many nearby palette colours each of F and B tries in the pair search.
const PAIR_NEIGHBOURS: usize = 4;

/// The colour model a cell is fitted with, in fit-space coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    /// Free ink and paper.
    Both,
    /// Free ink over fixed paper.
    Ink { paper: [f32; 3] },
    /// Fixed ink and paper.
    Mono { ink: [f32; 3], paper: [f32; 3] },
}

/// A cell's samples, channel-major (`p[c·n + i]`), with their sums.
#[derive(Debug, Clone, Copy)]
pub struct CellSamples<'a> {
    pub channels: usize,
    pub n: usize,
    pub p: &'a [f32],
    pub sum: [f32; 3],
    pub squares: [f32; 3],
}

impl<'a> CellSamples<'a> {
    pub fn new(p: &'a [f32], channels: usize) -> Self {
        let n = p.len() / channels;
        let mut sum = [0.0; 3];
        let mut squares = [0.0; 3];
        for c in 0..channels {
            for &v in &p[c * n..(c + 1) * n] {
                sum[c] += v;
                squares[c] += v * v;
            }
        }
        Self {
            channels,
            n,
            p,
            sum,
            squares,
        }
    }

    fn channel(&self, c: usize) -> &[f32] {
        &self.p[c * self.n..(c + 1) * self.n]
    }
}

/// A fitted glyph: its index in the bank, colours in fit space, what cells store for them when
/// drawn from a palette, the residual and the mean error per channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub glyph: usize,
    pub fg: [f32; 3],
    pub bg: [f32; 3],
    /// Palette choices, `u32::MAX` for none.
    pub fg_choice: u32,
    pub bg_choice: u32,
    pub residual: f32,
    pub error: [f32; 3],
}

/// Per-channel bounds of the colours.
pub type Bounds = [(f32, f32); 3];

/// Glyphs of one width at one sample grid, ready to score.
#[derive(Debug, Clone)]
pub struct Bank {
    /// Samples per glyph.
    pub n: usize,
    /// Atlas index of each glyph.
    pub glyphs: Vec<usize>,
    alpha: Vec<f32>,
    /// `lanes[group · n + i][j]` is coverage sample `i` of glyph `group · 8 + j`.
    lanes: Vec<[f32; LANES]>,
    /// Σα, Σα², Σα(1−α), Σ(1−α)² per glyph.
    m: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
    d: Vec<f32>,
    /// Per group: the score coefficients of the two-colour fit, Σα, Σα², 1/Σα².
    coef: Vec<[[f32; LANES]; 6]>,
}

impl Bank {
    /// The glyphs of `set` that are `wide` (or not), sampled `cols × rows` per cell.
    pub fn new(set: &GlyphSet, wide: bool, cols: u32, rows: u32) -> Option<Self> {
        let glyphs: Vec<usize> = (0..set.len()).filter(|&i| set.atlas.wide[i] == wide).collect();
        if glyphs.is_empty() {
            return None;
        }
        let n = (cols * rows) as usize * if wide { 2 } else { 1 };
        let mut alpha = Vec::with_capacity(glyphs.len() * n);
        for &g in &glyphs {
            alpha.extend(
                set.coverage_at(g, cols, rows)
                    .as_slice()
                    .iter()
                    .map(|v| v.clamp(0.0, 1.0)),
            );
        }
        Some(Self::from_alpha(glyphs, n, alpha))
    }

    /// A bank from coverage vectors of `n` samples each.
    pub fn from_alpha(glyphs: Vec<usize>, n: usize, alpha: Vec<f32>) -> Self {
        let k = glyphs.len();
        let groups = k.div_ceil(LANES);
        let mut lanes = vec![[0.0; LANES]; groups * n];
        let (mut m, mut a, mut b, mut d) = (vec![0.0; k], vec![0.0; k], vec![0.0; k], vec![0.0; k]);
        let mut coef = vec![[[0.0; LANES]; 6]; groups];
        let nf = n as f32;
        for g in 0..k {
            let row = &alpha[g * n..(g + 1) * n];
            for (i, &v) in row.iter().enumerate() {
                lanes[(g / LANES) * n + i][g % LANES] = v;
                m[g] += v;
                a[g] += v * v;
                b[g] += v * (1.0 - v);
                d[g] += (1.0 - v) * (1.0 - v);
            }
            let det = a[g] * d[g] - b[g] * b[g];
            let (cd, cb, ca) = if is_flat(a[g], b[g], d[g]) {
                // One colour, the mean: a score of (s₁ + s₀)² / n.
                (1.0 / nf, -2.0 / nf, 1.0 / nf)
            } else {
                (d[g] / det, 2.0 * b[g] / det, a[g] / det)
            };
            let lane = &mut coef[g / LANES];
            let j = g % LANES;
            lane[0][j] = cd;
            lane[1][j] = cb;
            lane[2][j] = ca;
            lane[3][j] = m[g];
            lane[4][j] = a[g];
            lane[5][j] = if a[g] > 1e-9 { 1.0 / a[g] } else { 0.0 };
        }
        Self {
            n,
            glyphs,
            alpha,
            lanes,
            m,
            a,
            b,
            d,
            coef,
        }
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// The coverage of group `g` of eight glyphs, sample by sample.
    pub(crate) fn lanes_of(&self, g: usize) -> &[[f32; LANES]] {
        &self.lanes[g * self.n..(g + 1) * self.n]
    }

    pub fn alpha(&self, k: usize) -> &[f32] {
        &self.alpha[k * self.n..(k + 1) * self.n]
    }

    /// Σα of glyph `k`.
    pub fn mass(&self, k: usize) -> f32 {
        self.m[k]
    }

    /// The part of every residual that does not depend on the glyph.
    pub fn base(cell: &CellSamples<'_>, model: &Model) -> f32 {
        let n = cell.n as f32;
        (0..cell.channels)
            .map(|c| match model {
                Model::Both => cell.squares[c],
                Model::Ink { paper } | Model::Mono { paper, .. } => {
                    let p = paper[c];
                    cell.squares[c] - 2.0 * p * cell.sum[c] + n * p * p
                }
            })
            .sum()
    }

    /// Scores every glyph (higher fits better; the unconstrained residual is `base − score`).
    pub fn score(&self, cell: &CellSamples<'_>, model: &Model, scores: &mut Vec<f32>) {
        let n = self.n;
        let groups = self.coef.len();
        scores.clear();
        scores.resize(groups * LANES, 0.0);
        for (g, coef) in self.coef.iter().enumerate() {
            let lanes = &self.lanes[g * n..(g + 1) * n];
            let mut acc = [0.0f32; LANES];
            for c in 0..cell.channels {
                let p = cell.channel(c);
                let mut u = [0.0f32; LANES];
                for (l, &v) in lanes.iter().zip(p) {
                    for j in 0..LANES {
                        u[j] += l[j] * v;
                    }
                }
                let s = cell.sum[c];
                match model {
                    Model::Both => {
                        for j in 0..LANES {
                            let (s1, s0) = (u[j], s - u[j]);
                            acc[j] += coef[0][j] * s1 * s1 - coef[1][j] * s1 * s0 + coef[2][j] * s0 * s0;
                        }
                    }
                    Model::Ink { paper } => {
                        let p = paper[c];
                        for j in 0..LANES {
                            let x = u[j] - p * coef[3][j];
                            acc[j] += x * x * coef[5][j];
                        }
                    }
                    Model::Mono { ink, paper } => {
                        let (p, delta) = (paper[c], ink[c] - paper[c]);
                        for j in 0..LANES {
                            acc[j] += 2.0 * delta * (u[j] - p * coef[3][j]) - delta * delta * coef[4][j];
                        }
                    }
                }
            }
            scores[g * LANES..(g + 1) * LANES].copy_from_slice(&acc);
        }
        scores.truncate(self.len());
    }

    /// The exact fit of glyph `k` with colours in `bounds` and, when given, from `choices`.
    pub fn eval(
        &self,
        k: usize,
        cell: &CellSamples<'_>,
        model: &Model,
        bounds: &Bounds,
        choices: Option<&Choices>,
        scratch: &mut Vec<usize>,
    ) -> Fit {
        let alpha = self.alpha(k);
        let ch = cell.channels;
        let mut u = [0.0f32; 3];
        for (c, u) in u.iter_mut().enumerate().take(ch) {
            *u = alpha.iter().zip(cell.channel(c)).map(|(a, p)| a * p).sum();
        }
        let (m, a, b, d) = (self.m[k], self.a[k], self.b[k], self.d[k]);
        let n = cell.n as f32;
        let flat = is_flat(a, b, d);
        // The residual of fixed colours, from the sums alone.
        let residual = |fg: &[f32; 3], bg: &[f32; 3]| -> f32 {
            (0..ch)
                .map(|c| {
                    let (s1, s0) = (u[c], cell.sum[c] - u[c]);
                    let (f, g) = (fg[c], bg[c]);
                    cell.squares[c] - 2.0 * (f * s1 + g * s0) + a * f * f + 2.0 * b * f * g + d * g * g
                })
                .sum::<f32>()
                .max(0.0)
        };
        let (mut fg, mut bg) = ([0.0; 3], [0.0; 3]);
        match model {
            Model::Both => {
                for c in 0..ch {
                    let (lo, hi) = bounds[c];
                    (fg[c], bg[c]) = if flat {
                        let mean = (cell.sum[c] / n).clamp(lo, hi);
                        (mean, mean)
                    } else {
                        box_fit(a, b, d, u[c], cell.sum[c] - u[c], lo, hi, cell.squares[c])
                    };
                }
            }
            Model::Ink { paper } => {
                bg = *paper;
                for c in 0..ch {
                    let (lo, hi) = bounds[c];
                    fg[c] = if a > 1e-9 {
                        (paper[c] + (u[c] - paper[c] * m) / a).clamp(lo, hi)
                    } else {
                        paper[c]
                    };
                }
            }
            Model::Mono { ink, paper } => {
                fg = *ink;
                bg = *paper;
            }
        }
        let (mut fg_choice, mut bg_choice) = (u32::MAX, u32::MAX);
        let mut best = residual(&fg, &bg);
        if let Some(choices) = choices {
            let pick = |i: usize| -> [f32; 3] { choices.coords[i] };
            match model {
                Model::Both if flat => {
                    // One colour shows; take the palette colour closest to it.
                    choices.nearest(fg, ch, PAIR_NEIGHBOURS, scratch);
                    let mut found = (f32::INFINITY, 0);
                    for &i in scratch.iter() {
                        let r = residual(&pick(i), &pick(i));
                        if r < found.0 {
                            found = (r, i);
                        }
                    }
                    best = found.0;
                    (fg, bg) = (pick(found.1), pick(found.1));
                    (fg_choice, bg_choice) = (choices.stored[found.1], choices.stored[found.1]);
                }
                Model::Both => {
                    choices.nearest(fg, ch, PAIR_NEIGHBOURS, scratch);
                    let mut fgs = [0usize; PAIR_NEIGHBOURS];
                    let count = scratch.len();
                    fgs[..count].copy_from_slice(scratch);
                    choices.nearest(bg, ch, PAIR_NEIGHBOURS, scratch);
                    let mut found = (f32::INFINITY, 0, 0);
                    for &i in &fgs[..count] {
                        for &j in scratch.iter() {
                            let r = residual(&pick(i), &pick(j));
                            if r < found.0 {
                                found = (r, i, j);
                            }
                        }
                    }
                    best = found.0;
                    (fg, bg) = (pick(found.1), pick(found.2));
                    (fg_choice, bg_choice) = (choices.stored[found.1], choices.stored[found.2]);
                }
                Model::Ink { .. } => {
                    choices.nearest(fg, ch, PAIR_NEIGHBOURS, scratch);
                    let mut found = (f32::INFINITY, 0);
                    for &i in scratch.iter() {
                        let r = residual(&pick(i), &bg);
                        if r < found.0 {
                            found = (r, i);
                        }
                    }
                    best = found.0;
                    fg = pick(found.1);
                    fg_choice = choices.stored[found.1];
                }
                Model::Mono { .. } => {}
            }
        }
        let mut error = [0.0; 3];
        for c in 0..ch {
            error[c] = (cell.sum[c] - fg[c] * m - bg[c] * (n - m)) / n;
        }
        Fit {
            glyph: k,
            fg,
            bg,
            fg_choice,
            bg_choice,
            residual: best,
            error,
        }
    }

    /// The best glyph for `cell`, refined best-first from the unconstrained scores. With
    /// `previous`, keeps that glyph when its residual is within `1 + hysteresis` of the best.
    #[expect(clippy::too_many_arguments, reason = "one cell's whole search")]
    pub fn best(
        &self,
        cell: &CellSamples<'_>,
        model: &Model,
        bounds: &Bounds,
        choices: Option<&Choices>,
        previous: Option<usize>,
        hysteresis: f32,
        scratch: &mut Scratch,
    ) -> Fit {
        self.score(cell, model, &mut scratch.scores);
        let base = Self::base(cell, model);
        let scores = &scratch.scores;
        let mut top = 0;
        for (k, &s) in scores.iter().enumerate() {
            if s > scores[top] {
                top = k;
            }
        }
        let mut best = self.eval(top, cell, model, bounds, choices, &mut scratch.near);
        let tolerance = 1e-5 * (base.abs() + 1.0);
        if best.residual > base - scores[top] + tolerance && !matches!(model, Model::Mono { .. }) {
            // Constraints cost something: try the next best until none can do better.
            let order = &mut scratch.order;
            order.clear();
            order.extend(0..scores.len());
            let keep = MAX_REFINE.min(order.len());
            order.select_nth_unstable_by(keep.saturating_sub(1), |&x, &y| {
                scores[y].total_cmp(&scores[x]).then(x.cmp(&y))
            });
            order.truncate(keep);
            order.sort_by(|&x, &y| scores[y].total_cmp(&scores[x]).then(x.cmp(&y)));
            for &k in order.iter().skip(1) {
                if base - scores[k] >= best.residual {
                    break;
                }
                let fit = self.eval(k, cell, model, bounds, choices, &mut scratch.near);
                if fit.residual < best.residual {
                    best = fit;
                }
            }
        }
        if let Some(prev) = previous
            && prev != best.glyph
        {
            let kept = self.eval(prev, cell, model, bounds, choices, &mut scratch.near);
            if kept.residual <= best.residual * (1.0 + hysteresis) + tolerance {
                return kept;
            }
        }
        best
    }

    /// The best of `candidates` by exact fit.
    pub fn best_of(
        &self,
        candidates: &[usize],
        cell: &CellSamples<'_>,
        model: &Model,
        bounds: &Bounds,
        choices: Option<&Choices>,
        scratch: &mut Scratch,
    ) -> Option<Fit> {
        candidates
            .iter()
            .map(|&k| self.eval(k, cell, model, bounds, choices, &mut scratch.near))
            .reduce(|a, b| if b.residual < a.residual { b } else { a })
    }
}

/// Buffers a search reuses from cell to cell.
#[derive(Debug, Default, Clone)]
pub struct Scratch {
    pub scores: Vec<f32>,
    pub order: Vec<usize>,
    pub near: Vec<usize>,
    pub samples: Vec<f32>,
    pub targets: Vec<f32>,
    pub query: Vec<f32>,
}

/// Whether a glyph's normal matrix is singular: its coverage is (nearly) the same everywhere.
fn is_flat(a: f32, b: f32, d: f32) -> bool {
    let det = a * d - b * b;
    let scale = (a + d) * (a + d);
    det <= 1e-5 * scale
}

/// The least-squares `(F, B)` of one channel with both in `lo..=hi`: the unconstrained solution
/// if it is inside, else the best on the box's edges (the problem is convex, so one of them).
#[expect(clippy::too_many_arguments, reason = "the terms of one quadratic")]
fn box_fit(a: f32, b: f32, d: f32, s1: f32, s0: f32, lo: f32, hi: f32, q: f32) -> (f32, f32) {
    let det = a * d - b * b;
    let f = (d * s1 - b * s0) / det;
    let g = (a * s0 - b * s1) / det;
    if (lo..=hi).contains(&f) && (lo..=hi).contains(&g) {
        return (f, g);
    }
    let cost = |f: f32, g: f32| q - 2.0 * (f * s1 + g * s0) + a * f * f + 2.0 * b * f * g + d * g * g;
    let mut best = (f32::INFINITY, lo, lo);
    let solve = |num: f32, den: f32| if den > 1e-9 { (num / den).clamp(lo, hi) } else { lo };
    for edge in [lo, hi] {
        let g = solve(s0 - b * edge, d);
        let c = cost(edge, g);
        if c < best.0 {
            best = (c, edge, g);
        }
        let f = solve(s1 - b * edge, a);
        let c = cost(f, edge);
        if c < best.0 {
            best = (c, f, edge);
        }
    }
    (best.1, best.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank(glyphs: &[&[f32]]) -> Bank {
        let n = glyphs[0].len();
        Bank::from_alpha(
            (0..glyphs.len()).collect(),
            n,
            glyphs.iter().flat_map(|g| g.iter().copied()).collect(),
        )
    }

    const UNIT: Bounds = [(0.0, 1.0); 3];

    #[test]
    fn recovers_the_colours_of_a_two_colour_cell() {
        // A glyph with fractional coverage, and a cell drawn with it in two colours.
        let alpha = [0.0, 0.25, 1.0, 0.5, 0.75, 0.1];
        let other = [1.0, 1.0, 0.0, 0.0, 0.5, 0.5];
        let (f, g) = ([0.9, 0.2, 0.4], [0.1, 0.7, 0.3]);
        let mut p = vec![0.0; 18];
        for c in 0..3 {
            for (i, a) in alpha.iter().enumerate() {
                p[c * 6 + i] = a * f[c] + (1.0 - a) * g[c];
            }
        }
        let b = bank(&[&other, &alpha, &[0.0; 6], &[1.0; 6]]);
        let cell = CellSamples::new(&p, 3);
        let fit = b.best(&cell, &Model::Both, &UNIT, None, None, 0.0, &mut Scratch::default());
        assert_eq!(fit.glyph, 1);
        for c in 0..3 {
            assert!((fit.fg[c] - f[c]).abs() < 1e-4, "{fit:?}");
            assert!((fit.bg[c] - g[c]).abs() < 1e-4, "{fit:?}");
        }
        assert!(fit.residual < 1e-6);
        assert!(fit.error.iter().all(|e| e.abs() < 1e-5));
    }

    #[test]
    fn flat_glyphs_fit_one_colour() {
        let b = bank(&[&[0.0; 4], &[1.0; 4], &[1.0, 1.0, 0.0, 0.0]]);
        let p = [0.5, 0.5, 0.5, 0.5];
        let cell = CellSamples::new(&p, 1);
        let fit = b.best(&cell, &Model::Both, &UNIT, None, None, 0.0, &mut Scratch::default());
        assert!(fit.residual < 1e-6);
        assert!(fit.glyph < 2);
        assert!((fit.fg[0] - 0.5).abs() < 1e-6 && (fit.bg[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn constrained_fits_stay_in_range_and_beat_their_bound() {
        // A sparse glyph on a bright cell asks for an ink brighter than white.
        let dot = [0.0, 0.1, 0.0, 0.0];
        let b = bank(&[&dot, &[1.0; 4], &[0.0; 4]]);
        let p = [0.9, 1.0, 0.9, 0.9];
        let cell = CellSamples::new(&p, 1);
        let fit = b.best(&cell, &Model::Both, &UNIT, None, None, 0.0, &mut Scratch::default());
        assert!((0.0..=1.0).contains(&fit.fg[0]) && (0.0..=1.0).contains(&fit.bg[0]));
        let mut scores = Vec::new();
        b.score(&cell, &Model::Both, &mut scores);
        let base = Bank::base(&cell, &Model::Both);
        assert!(fit.residual >= base - scores[fit.glyph] - 1e-6);
    }

    #[test]
    fn mono_and_ink_models_agree_with_brute_force() {
        let glyphs: [&[f32]; 3] = [&[0.0, 0.0, 1.0, 1.0], &[1.0, 0.5, 0.0, 0.0], &[0.2, 0.2, 0.2, 0.9]];
        let b = bank(&glyphs);
        let p = [0.9, 0.4, 0.1, 0.0];
        let cell = CellSamples::new(&p, 1);
        let (ink, paper) = ([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
        let model = Model::Mono { ink, paper };
        let fit = b.best(&cell, &model, &UNIT, None, None, 0.0, &mut Scratch::default());
        let brute = (0..3)
            .map(|k| {
                let e: f32 = glyphs[k].iter().zip(&p).map(|(a, p)| (p - a * ink[0]).powi(2)).sum();
                (e, k)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .unwrap();
        assert_eq!(fit.glyph, brute.1);
        assert!((fit.residual - brute.0).abs() < 1e-5);
        let ink_fit = b.best(
            &cell,
            &Model::Ink { paper },
            &UNIT,
            None,
            None,
            0.0,
            &mut Scratch::default(),
        );
        assert_eq!(ink_fit.bg, paper);
        assert!(ink_fit.residual <= fit.residual + 1e-6);
    }

    #[test]
    fn hysteresis_keeps_a_close_previous_glyph() {
        let b = bank(&[&[1.0, 0.0, 0.0, 0.0], &[1.0, 0.1, 0.0, 0.0]]);
        let p = [1.0, 0.0, 0.0, 0.05];
        let cell = CellSamples::new(&p, 1);
        let mut scratch = Scratch::default();
        let model = Model::Mono {
            ink: [1.0; 3],
            paper: [0.0; 3],
        };
        let fresh = b.best(&cell, &model, &UNIT, None, None, 0.0, &mut scratch);
        assert_eq!(fresh.glyph, 0);
        let kept = b.best(&cell, &model, &UNIT, None, Some(1), 5.0, &mut scratch);
        assert_eq!(kept.glyph, 1);
        let dropped = b.best(&cell, &model, &UNIT, None, Some(1), 0.0, &mut scratch);
        assert_eq!(dropped.glyph, 0);
    }
}
