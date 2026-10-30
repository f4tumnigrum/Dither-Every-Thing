//! Blurs and denoisers: box, bilateral, guided, median, Kuwahara (classic and anisotropic) and
//! non-local means. Every one reads past the edges by repeating the border samples.

use dither_base::par::BAND_ROWS;
use dither_base::{CancelToken, Cancelled, Plane};

use crate::edge::{structure_tensor, tangent};
use crate::util::{bands, clamp, cloned, pad_row, same_size, try_bands, try_bands_stacked, zip};

/// The mean of the `(2r + 1)²` samples around each sample. Running sums make the cost per sample
/// independent of the radius; they add in `f64`, so long rows do not drift.
pub fn box_blur(input: &Plane<f32>, radius: u32) -> Plane<f32> {
    if radius == 0 || input.is_empty() {
        return input.clone();
    }
    let r = radius as isize;
    let (w, h) = (input.width() as usize, input.height() as usize);
    let n = f64::from(2 * radius + 1);
    let across = bands(input.width(), input.height(), BAND_ROWS, |first, band| {
        for (i, out) in band.chunks_mut(w).enumerate() {
            let row = input.row((first + i) as u32);
            let at = |j: isize| f64::from(row[clamp(j, w)]);
            let mut sum: f64 = (-r..=r).map(at).sum();
            for (x, o) in out.iter_mut().enumerate() {
                *o = (sum / n) as f32;
                let x = x as isize;
                sum += at(x + r + 1) - at(x - r);
            }
        }
    });
    // Down the columns, restarting the sums at each band; bands are tall enough that restarting
    // costs little.
    let rows = (4 * radius as usize).max(4 * BAND_ROWS);
    bands(input.width(), input.height(), rows, |first, band| {
        let mut sum = vec![0.0f64; w];
        let add = |sum: &mut [f64], y: isize, sign: f64| {
            for (s, &v) in sum.iter_mut().zip(across.row(clamp(y, h) as u32)) {
                *s += sign * f64::from(v);
            }
        };
        let first = first as isize;
        for y in first - r..=first + r {
            add(&mut sum, y, 1.0);
        }
        for (i, out) in band.chunks_mut(w).enumerate() {
            let y = first + i as isize;
            for (o, s) in out.iter_mut().zip(&sum) {
                *o = (s / n) as f32;
            }
            add(&mut sum, y + r + 1, 1.0);
            add(&mut sum, y - r, -1.0);
        }
    })
}

/// Entries in the tables that stand in for `exp(-t)`.
const EXP_STEPS: usize = 1024;

/// `exp(-t)` for `t` in `0..limit` in [`EXP_STEPS`] steps, so inner loops look weights up instead of
/// calling `expf`. The table comes from `libm`, so it is the same everywhere.
fn exp_table(limit: f32) -> Vec<f32> {
    (0..EXP_STEPS)
        .map(|i| libm::expf(-(i as f32 + 0.5) * limit / EXP_STEPS as f32))
        .collect()
}

/// The bilateral filter (Tomasi and Manduchi 1998): a Gaussian blur of `sigma_space` pixels whose
/// weights also fall off with the difference in value, a Gaussian of `sigma_range`, so edges stay.
/// The planes are filtered together: the difference is the distance between whole pixels.
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn bilateral(
    planes: &[&Plane<f32>],
    sigma_space: f32,
    sigma_range: f32,
    cancel: &CancelToken,
) -> Result<Vec<Plane<f32>>, Cancelled> {
    let (width, height) = same_size(planes);
    if sigma_space <= 0.0 || sigma_range <= 0.0 || planes[0].is_empty() {
        return Ok(cloned(planes));
    }
    let r = (2.0 * sigma_space).ceil().max(1.0) as usize;
    let mut taps = Vec::new();
    for dy in -(r as isize)..=r as isize {
        for dx in -(r as isize)..=r as isize {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 <= (r * r) as f32 {
                taps.push((dx, dy, libm::expf(-d2 / (2.0 * sigma_space * sigma_space))));
            }
        }
    }
    const LIMIT: f32 = 9.0;
    let range = exp_table(LIMIT);
    let scale = EXP_STEPS as f32 / LIMIT / (2.0 * sigma_range * sigma_range);
    let (ch, w, h) = (planes.len(), width as usize, height as usize);
    let pw = w + 2 * r;
    try_bands_stacked(ch, width, height, BAND_ROWS, cancel, |first, band| {
        let rows = band.len() / (ch * w);
        let ph = rows + 2 * r;
        let mut pad = vec![0.0f32; ch * ph * pw];
        for (c, plane) in planes.iter().enumerate() {
            for k in 0..ph {
                let y = clamp((first + k) as isize - r as isize, h);
                pad_row(plane.row(y as u32), r, &mut pad[(c * ph + k) * pw..][..pw]);
            }
        }
        for (i, out) in band.chunks_mut(ch * w).enumerate() {
            for x in 0..w {
                let centre = |c: usize| pad[(c * ph + i + r) * pw + x + r];
                let mut middle = [0.0f32; 4];
                for (c, m) in middle.iter_mut().enumerate().take(ch) {
                    *m = centre(c);
                }
                let (mut sum, mut total) = ([0.0f32; 4], 0.0f32);
                for &(dx, dy, ws) in &taps {
                    let k = (i + r).wrapping_add_signed(dy);
                    let j = (x + r).wrapping_add_signed(dx);
                    let mut d2 = 0.0f32;
                    let mut v = [0.0f32; 4];
                    for c in 0..ch {
                        v[c] = pad[(c * ph + k) * pw + j];
                        let d = v[c] - middle[c];
                        d2 += d * d;
                    }
                    let index = (d2 * scale) as usize;
                    if index < EXP_STEPS {
                        let weight = ws * range[index];
                        total += weight;
                        for c in 0..ch {
                            sum[c] += weight * v[c];
                        }
                    }
                }
                for c in 0..ch {
                    out[c * w + x] = sum[c] / total;
                }
            }
        }
    })
}

/// The guided filter (He, Sun and Tang 2010): smooths `input` while keeping the edges of `guide`,
/// a local linear model of the guide fitted in windows of `radius` with regularization `eps`
/// (larger smooths more). Built from box means, so the cost does not grow with the radius.
///
/// # Panics
/// If the planes differ in size.
pub fn guided(input: &Plane<f32>, guide: &Plane<f32>, radius: u32, eps: f32) -> Plane<f32> {
    assert_eq!(
        (input.width(), input.height()),
        (guide.width(), guide.height()),
        "guide of a different size"
    );
    if radius == 0 || input.is_empty() {
        return input.clone();
    }
    let mean_i = box_blur(guide, radius);
    let mean_p = box_blur(input, radius);
    let corr_i = box_blur(&guide.map(|v| v * v), radius);
    let corr_ip = box_blur(&zip(guide, input, |i, p| i * p), radius);
    let var_i = zip(&corr_i, &mean_i, |c, m| c - m * m);
    let cov_ip = zip(&corr_ip, &zip(&mean_i, &mean_p, |i, p| i * p), |c, ip| c - ip);
    let a = zip(&cov_ip, &var_i, |c, v| c / (v + eps));
    let b = zip(&mean_p, &zip(&a, &mean_i, |a, m| a * m), |p, am| p - am);
    let mean_a = box_blur(&a, radius);
    let mean_b = box_blur(&b, radius);
    zip(&zip(&mean_a, guide, |a, i| a * i), &mean_b, |ai, b| ai + b)
}

/// Histogram bins of [`median`]: 12 bits over `0..=1`, or wider for planes reaching beyond it.
const MEDIAN_BINS: usize = 4096;

/// The largest radius [`median`] takes.
pub const MEDIAN_MAX_RADIUS: u32 = 8;

/// The median of the `(2r + 1)²` samples around each sample, `r` up to [`MEDIAN_MAX_RADIUS`].
/// Huang's sliding histogram (Huang, Yang and Tang 1979): each step along a row adds one column
/// and removes another, and the median moves from where it was.
///
/// Samples are binned in 4096 steps over `0..=1` (widened to take in samples outside it), so the
/// result is the median to within one step: the sample itself where it falls in the median's bin,
/// which keeps smooth areas exact, else the bin's value. The bins do not depend on the rest of the
/// plane for samples in `0..=1`, so a tile gives the same result as the whole.
pub fn median(input: &Plane<f32>, radius: u32, cancel: &CancelToken) -> Result<Plane<f32>, Cancelled> {
    let radius = radius.min(MEDIAN_MAX_RADIUS);
    if radius == 0 || input.is_empty() {
        return Ok(input.clone());
    }
    let (lo, hi) = input
        .as_slice()
        .iter()
        .filter(|v| v.is_finite())
        .fold((0.0f32, 1.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let top = (MEDIAN_BINS - 1) as f32;
    let to_bin = top / (hi - lo);
    let bins = input.map(|v| ((v - lo) * to_bin + 0.5).clamp(0.0, top) as u16);
    let step = (hi - lo) / top;
    let (w, h, r) = (input.width() as usize, input.height() as usize, radius as isize);
    let rank = ((2 * r + 1) * (2 * r + 1) / 2) as u32;
    try_bands(input.width(), input.height(), BAND_ROWS, cancel, |first, band| {
        let mut hist = vec![0u32; MEDIAN_BINS];
        for (i, out) in band.chunks_mut(w).enumerate() {
            let y = (first + i) as isize;
            let rows: Vec<&[u16]> = (y - r..=y + r).map(|y| bins.row(clamp(y, h) as u32)).collect();
            let (source, row_bins) = (input.row(y as u32), bins.row(y as u32));
            hist.fill(0);
            for row in &rows {
                for x in -r..=r {
                    hist[usize::from(row[clamp(x, w)])] += 1;
                }
            }
            // `median` is the bin holding sample `rank` in order; `below` counts samples in lower bins.
            let (mut median, mut below) = (0usize, 0u32);
            for (x, o) in out.iter_mut().enumerate() {
                while below > rank {
                    median -= 1;
                    below -= hist[median];
                }
                while below + hist[median] <= rank {
                    below += hist[median];
                    median += 1;
                }
                let own = row_bins[x];
                *o = if usize::from(own) == median {
                    source[x]
                } else {
                    lo + median as f32 * step
                };
                if x + 1 < w {
                    let (add, remove) = (clamp(x as isize + r + 1, w), clamp(x as isize - r, w));
                    for row in &rows {
                        let (a, d) = (usize::from(row[add]), usize::from(row[remove]));
                        hist[a] += 1;
                        hist[d] -= 1;
                        below = below + u32::from(a < median) - u32::from(d < median);
                    }
                }
            }
        }
    })
}

/// Summed-area tables of a band of `planes` padded by `pad` on every side: for each channel the
/// sums of the samples and of their squares, `(rows + 1) × (cols + 1)` in `f64`.
struct Tables {
    cols: usize,
    sums: Vec<Vec<f64>>,
    squares: Vec<Vec<f64>>,
}

impl Tables {
    fn new(planes: &[&Plane<f32>], first: usize, rows: usize, pad: usize) -> Self {
        let (w, h) = (planes[0].width() as usize, planes[0].height() as usize);
        let (ext_rows, ext_cols) = (rows + 2 * pad, w + 2 * pad);
        let stride = ext_cols + 1;
        let mut sums = Vec::with_capacity(planes.len());
        let mut squares = Vec::with_capacity(planes.len());
        let mut padded = vec![0.0f32; ext_cols];
        for plane in planes {
            let mut s = vec![0.0f64; (ext_rows + 1) * stride];
            let mut q = vec![0.0f64; (ext_rows + 1) * stride];
            for k in 0..ext_rows {
                let y = clamp((first + k) as isize - pad as isize, h);
                pad_row(plane.row(y as u32), pad, &mut padded);
                let (mut rs, mut rq) = (0.0f64, 0.0f64);
                for (j, &v) in padded.iter().enumerate() {
                    let v = f64::from(v);
                    rs += v;
                    rq += v * v;
                    s[(k + 1) * stride + j + 1] = s[k * stride + j + 1] + rs;
                    q[(k + 1) * stride + j + 1] = q[k * stride + j + 1] + rq;
                }
            }
            sums.push(s);
            squares.push(q);
        }
        Self {
            cols: stride,
            sums,
            squares,
        }
    }

    /// The sum and sum of squares of channel `c` over padded rows `r0..r1` and columns `c0..c1`.
    fn area(&self, c: usize, (r0, r1): (usize, usize), (c0, c1): (usize, usize)) -> (f64, f64) {
        let at = |t: &[f64]| {
            t[r1 * self.cols + c1] - t[r0 * self.cols + c1] - t[r1 * self.cols + c0] + t[r0 * self.cols + c0]
        };
        (at(&self.sums[c]), at(&self.squares[c]))
    }
}

/// The Kuwahara filter (Kuwahara et al. 1976): each sample becomes the mean of whichever of the
/// four `(r + 1)²` squares meeting at it varies least, summing the variance over the planes. Flat
/// patches with sharp boundaries, like paint. Summed-area tables make the cost independent of `r`.
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn kuwahara(planes: &[&Plane<f32>], radius: u32, cancel: &CancelToken) -> Result<Vec<Plane<f32>>, Cancelled> {
    let (width, height) = same_size(planes);
    if radius == 0 || planes[0].is_empty() {
        return Ok(cloned(planes));
    }
    let (ch, w, r) = (planes.len(), width as usize, radius as usize);
    let n = ((r + 1) * (r + 1)) as f64;
    let rows = (4 * r).max(BAND_ROWS);
    try_bands_stacked(ch, width, height, rows, cancel, |first, band| {
        let band_rows = band.len() / (ch * w);
        let tables = Tables::new(planes, first, band_rows, r);
        for (i, out) in band.chunks_mut(ch * w).enumerate() {
            for x in 0..w {
                // Padded coordinates: the sample sits at (i + r, x + r).
                let (top, bottom) = ((i, i + r + 1), (i + r, i + 2 * r + 1));
                let (left, right) = ((x, x + r + 1), (x + r, x + 2 * r + 1));
                let quadrants = [(top, left), (top, right), (bottom, left), (bottom, right)];
                let mut best = (f64::INFINITY, 0usize);
                for (q, &(ys, xs)) in quadrants.iter().enumerate() {
                    let variance: f64 = (0..ch)
                        .map(|c| {
                            let (s, sq) = tables.area(c, ys, xs);
                            let mean = s / n;
                            (sq / n - mean * mean).max(0.0)
                        })
                        .sum();
                    if variance < best.0 {
                        best = (variance, q);
                    }
                }
                let (ys, xs) = quadrants[best.1];
                for c in 0..ch {
                    out[c * w + x] = (tables.area(c, ys, xs).0 / n) as f32;
                }
            }
        }
    })
}

/// Settings of [`anisotropic_kuwahara`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anisotropic {
    /// Radius of the filter disc in pixels before it stretches into an ellipse.
    pub radius: f32,
    /// How strongly the least varying sectors win, `q` in the paper; 8 is typical.
    pub sharpness: f32,
    /// How much the ellipse may stretch: smaller stretches more, `α` in the paper; 1 is typical.
    pub alpha: f32,
    /// Smoothing of the structure tensor in pixels.
    pub tensor_sigma: f32,
}

impl Default for Anisotropic {
    fn default() -> Self {
        Self {
            radius: 6.0,
            sharpness: 8.0,
            alpha: 1.0,
            tensor_sigma: 2.0,
        }
    }
}

/// Sectors of [`anisotropic_kuwahara`].
const SECTORS: usize = 8;

/// The anisotropic Kuwahara filter (Kyprianidis, Kang and Döllner 2009). The filter disc stretches
/// into an ellipse along the local orientation from the smoothed structure tensor, and is split into
/// eight overlapping sectors whose means are blended by how little they vary. Strokes follow edges
/// and flat areas stay flat. The sector weights are the polynomial ones of Kyprianidis, Semmo, Kang
/// and Döllner (2010), which need no precomputed texture.
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn anisotropic_kuwahara(
    planes: &[&Plane<f32>],
    settings: &Anisotropic,
    cancel: &CancelToken,
) -> Result<Vec<Plane<f32>>, Cancelled> {
    let (width, height) = same_size(planes);
    if settings.radius < 1.0 || planes[0].is_empty() {
        return Ok(cloned(planes));
    }
    let tensor = structure_tensor(planes, settings.tensor_sigma);
    cancel.check()?;
    let flow = tangent(&tensor);
    let (ch, w, h) = (planes.len(), width as usize, height as usize);
    let radius = settings.radius;
    let alpha = settings.alpha.max(1e-3);
    // Sector overlap near the centre of about two pixels, and boundaries at ±π/8 on the rim.
    let zeta = (2.0 / radius).min(0.5);
    let (sin, cos) = libm::sincosf(std::f32::consts::PI / SECTORS as f32);
    let eta = (zeta + cos) / (sin * sin);
    let gauss: Vec<f32> = (0..=256).map(|i| libm::expf(-0.781_25 * i as f32 / 256.0)).collect();
    let half_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
    let exponent = settings.sharpness / 2.0;
    try_bands_stacked(ch, width, height, BAND_ROWS, cancel, |first, band| {
        for (i, out) in band.chunks_mut(ch * w).enumerate() {
            let y = first + i;
            for x in 0..w {
                let (tx, ty, anisotropy) = (
                    flow[0].get(x as u32, y as u32),
                    flow[1].get(x as u32, y as u32),
                    flow[2].get(x as u32, y as u32),
                );
                let a = radius * ((alpha + anisotropy) / alpha).clamp(0.1, 2.0);
                let b = radius * (alpha / (alpha + anisotropy)).clamp(0.1, 2.0);
                let reach_x = (a * a * tx * tx + b * b * ty * ty).sqrt() as isize;
                let reach_y = (a * a * ty * ty + b * b * tx * tx).sqrt() as isize;
                let mut mean = [[0.0f32; 4]; SECTORS];
                let mut square = [[0.0f32; 4]; SECTORS];
                let mut total = [0.0f32; SECTORS];
                let (inv_a, inv_b) = (1.0 / a, 1.0 / b);
                for j in -reach_y..=reach_y {
                    let row = clamp(y as isize + j, h) as u32;
                    let rows: [&[f32]; 4] = std::array::from_fn(|c| planes.get(c).map_or(&[][..], |p| p.row(row)));
                    for k in -reach_x..=reach_x {
                        let (fx, fy) = (k as f32, j as f32);
                        // Rotate the tangent onto x, then squash the ellipse into the unit disc.
                        let vx = (tx * fx + ty * fy) * inv_a;
                        let vy = (-ty * fx + tx * fy) * inv_b;
                        let d2 = vx * vx + vy * vy;
                        if d2 > 1.0 {
                            continue;
                        }
                        let mut weights = [0.0f32; SECTORS];
                        let poly = |along: f32, across: f32| {
                            let z = (along + zeta - eta * across * across).max(0.0);
                            z * z
                        };
                        let (ux, uy) = (half_sqrt2 * (vx - vy), half_sqrt2 * (vx + vy));
                        weights[0] = poly(vy, vx);
                        weights[2] = poly(-vx, vy);
                        weights[4] = poly(-vy, vx);
                        weights[6] = poly(vx, vy);
                        weights[1] = poly(uy, ux);
                        weights[3] = poly(-ux, uy);
                        weights[5] = poly(-uy, ux);
                        weights[7] = poly(ux, uy);
                        let sum: f32 = weights.iter().sum();
                        if sum <= 1e-12 {
                            continue;
                        }
                        let g = gauss[(d2 * 256.0) as usize] / sum;
                        let column = clamp(x as isize + k, w);
                        let mut v = [0.0f32; 4];
                        for c in 0..ch {
                            v[c] = rows[c][column];
                        }
                        for s in 0..SECTORS {
                            let wk = weights[s] * g;
                            if wk > 0.0 {
                                total[s] += wk;
                                for c in 0..ch {
                                    mean[s][c] += wk * v[c];
                                    square[s][c] += wk * v[c] * v[c];
                                }
                            }
                        }
                    }
                }
                let (mut sum, mut weight) = ([0.0f32; 4], 0.0f32);
                for s in 0..SECTORS {
                    let mut variance = 0.0f32;
                    let mut m = [0.0f32; 4];
                    for c in 0..ch {
                        m[c] = mean[s][c] / total[s];
                        variance += (square[s][c] / total[s] - m[c] * m[c]).abs();
                    }
                    let wk = 1.0 / (1.0 + libm::powf(255.0 * variance, exponent));
                    weight += wk;
                    for c in 0..ch {
                        sum[c] += wk * m[c];
                    }
                }
                for c in 0..ch {
                    out[c * w + x] = sum[c] / weight;
                }
            }
        }
    })
}

/// Settings of [`denoise`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Denoise {
    /// How different patches may be and still average, `h` in the paper, in sample units.
    pub strength: f32,
    /// How far away similar patches are looked for, in pixels.
    pub search: u32,
    /// Radius of the patches compared, in pixels.
    pub patch: u32,
}

impl Default for Denoise {
    fn default() -> Self {
        Self {
            strength: 0.08,
            search: 3,
            patch: 1,
        }
    }
}

/// Non-local means (Buades, Coll and Morel 2005) in a small search window: each sample becomes the
/// average of the samples around it, weighted by how alike the patches around the two are. The
/// patch distances for each offset are box sums over a band, as in Darbon et al. (2008); the pixel
/// itself counts as much as its most similar neighbour.
///
/// # Panics
/// If `planes` is not 1 to 4 planes of one size.
pub fn denoise(planes: &[&Plane<f32>], settings: &Denoise, cancel: &CancelToken) -> Result<Vec<Plane<f32>>, Cancelled> {
    let (width, height) = same_size(planes);
    if settings.strength <= 0.0 || settings.search == 0 || planes[0].is_empty() {
        return Ok(cloned(planes));
    }
    let (ch, w, h) = (planes.len(), width as usize, height as usize);
    let (s, p) = (settings.search as isize, settings.patch as usize);
    const LIMIT: f32 = 10.0;
    let table = exp_table(LIMIT);
    let samples = (ch * (2 * p + 1) * (2 * p + 1)) as f32;
    let scale = EXP_STEPS as f32 / LIMIT / (settings.strength * settings.strength * samples);
    try_bands_stacked(ch, width, height, BAND_ROWS, cancel, |first, band| {
        let rows = band.len() / (ch * w);
        let (ext_rows, ext_cols) = (rows + 2 * p, w + 2 * p);
        let at = |c: usize, y: isize, x: isize| planes[c].get(clamp(x, w) as u32, clamp(y, h) as u32);
        let mut diff = vec![0.0f32; ext_rows * ext_cols];
        let mut column = vec![0.0f32; rows * ext_cols];
        let mut sum = vec![0.0f32; ch * rows * w];
        let mut total = vec![0.0f32; rows * w];
        let mut best = vec![0.0f32; rows * w];
        for oy in -s..=s {
            for ox in -s..=s {
                if (ox, oy) == (0, 0) {
                    continue;
                }
                for k in 0..ext_rows {
                    let y = (first + k) as isize - p as isize;
                    for j in 0..ext_cols {
                        let x = j as isize - p as isize;
                        let mut d = 0.0f32;
                        for c in 0..ch {
                            let e = at(c, y, x) - at(c, y + oy, x + ox);
                            d += e * e;
                        }
                        diff[k * ext_cols + j] = d;
                    }
                }
                for i in 0..rows {
                    for j in 0..ext_cols {
                        column[i * ext_cols + j] = (0..=2 * p).map(|d| diff[(i + d) * ext_cols + j]).sum();
                    }
                }
                for i in 0..rows {
                    let y = (first + i) as isize;
                    for x in 0..w {
                        let distance: f32 = column[i * ext_cols + x..][..=2 * p].iter().sum();
                        let index = (distance * scale) as usize;
                        if index >= EXP_STEPS {
                            continue;
                        }
                        let weight = table[index];
                        let at_xy = i * w + x;
                        total[at_xy] += weight;
                        best[at_xy] = best[at_xy].max(weight);
                        for c in 0..ch {
                            sum[(c * rows + i) * w + x] += weight * at(c, y + oy, x as isize + ox);
                        }
                    }
                }
            }
        }
        for (i, out) in band.chunks_mut(ch * w).enumerate() {
            let y = first + i;
            for x in 0..w {
                let at_xy = i * w + x;
                let own = best[at_xy];
                let weight = total[at_xy] + own;
                for c in 0..ch {
                    let v = planes[c].get(x as u32, y as u32);
                    out[c * w + x] = if weight > 0.0 {
                        (sum[(c * rows + i) * w + x] + own * v) / weight
                    } else {
                        v
                    };
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testing::{in_pool, max_difference, picture};

    fn never() -> CancelToken {
        CancelToken::never()
    }

    #[test]
    fn box_blur_keeps_flat_and_sums_to_one() {
        let flat = Plane::new(13, 9, 0.3f32);
        assert_eq!(box_blur(&flat, 3), flat);
        let spot = Plane::from_fn(31, 31, |x, y| if (x, y) == (15, 15) { 1.0 } else { 0.0 });
        let out = box_blur(&spot, 2);
        let total: f32 = out.as_slice().iter().sum();
        assert!((total - 1.0).abs() < 1e-5);
        assert!((out.get(13, 17) - 1.0 / 25.0).abs() < 1e-6 && out.get(12, 15).abs() < 1e-7);
    }

    #[test]
    fn box_blur_matches_direct_sums() {
        let input = picture(37, 150, 1);
        for radius in [1, 4, 20] {
            let r = radius as isize;
            let (w, h) = (37usize, 150usize);
            let plain = Plane::from_fn(37, 150, |x, y| {
                let mut s = 0.0f64;
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (sx, sy) = (clamp(x as isize + dx, w), clamp(y as isize + dy, h));
                        s += f64::from(input.get(sx as u32, sy as u32));
                    }
                }
                (s / ((2 * r + 1) * (2 * r + 1)) as f64) as f32
            });
            assert!(
                max_difference(&box_blur(&input, radius), &plain) < 1e-5,
                "radius {radius}"
            );
        }
    }

    #[test]
    fn bilateral_keeps_flat_and_edges() {
        let flat = Plane::new(12, 10, 0.6f32);
        let out = bilateral(&[&flat], 2.0, 0.1, &never()).unwrap();
        assert!(max_difference(&out[0], &flat) < 1e-6);
        let step = Plane::from_fn(20, 6, |x, _| if x < 10 { 0.1 } else { 0.9 });
        let out = bilateral(&[&step], 3.0, 0.05, &never()).unwrap();
        assert!(max_difference(&out[0], &step) < 1e-3, "the step survives");
        let blurred = crate::blur(&step, 3.0);
        assert!(max_difference(&blurred, &step) > 0.1);
    }

    #[test]
    fn bilateral_impulse_with_wide_range_sums_to_one() {
        let spot = Plane::from_fn(25, 25, |x, y| if (x, y) == (12, 12) { 1.0 } else { 0.0 });
        // A range sigma far wider than the values makes it a plain (normalized per pixel) Gaussian.
        let out = bilateral(&[&spot], 2.0, 100.0, &never()).unwrap();
        let total: f32 = out[0].as_slice().iter().sum();
        assert!((total - 1.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn guided_keeps_flat_and_smooths_noise() {
        let flat = Plane::new(16, 16, 0.25f32);
        assert!(max_difference(&guided(&flat, &flat, 3, 0.01), &flat) < 1e-5);
        let noisy = picture(32, 32, 3);
        let out = guided(&noisy, &noisy, 2, 0.05);
        let roughness = |p: &Plane<f32>| -> f32 {
            p.rows()
                .map(|r| r.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>())
                .sum()
        };
        assert!(roughness(&out) < roughness(&noisy) * 0.8);
        // Tiny eps keeps the guide's own structure: filtering a picture by itself changes little.
        assert!(max_difference(&guided(&noisy, &noisy, 2, 1e-6), &noisy) < 1e-2);
    }

    #[test]
    fn median_removes_salt_and_keeps_steps() {
        let mut salted = Plane::from_fn(15, 15, |x, _| if x < 7 { 0.0 } else { 1.0 });
        salted.set(3, 3, 1.0);
        salted.set(11, 9, 0.0);
        let out = median(&salted, 1, &never()).unwrap();
        let clean = Plane::from_fn(15, 15, |x, _| if x < 7 { 0.0 } else { 1.0 });
        assert_eq!(out, clean);
        let flat = Plane::new(9, 9, 0.4f32);
        assert_eq!(median(&flat, 3, &never()).unwrap(), flat);
    }

    #[test]
    fn median_matches_sorting() {
        let input = picture(23, 19, 5);
        let (lo, hi) = input
            .as_slice()
            .iter()
            .fold((1.0f32, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
        for radius in [1, 2, 8] {
            let out = median(&input, radius, &never()).unwrap();
            let r = radius as isize;
            for (x, y) in [(0, 0), (5, 7), (22, 18), (11, 3)] {
                let mut window = Vec::new();
                for dy in -r..=r {
                    for dx in -r..=r {
                        window.push(input.get(clamp(x + dx, 23) as u32, clamp(y + dy, 19) as u32));
                    }
                }
                window.sort_by(f32::total_cmp);
                let expected = window[window.len() / 2];
                let got = out.get(x as u32, y as u32);
                assert!(
                    (got - expected).abs() <= (hi - lo) / 4095.0,
                    "r {radius} at {x},{y}: {got} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn kuwahara_keeps_flat_and_steps() {
        let flat = Plane::new(11, 9, 0.7f32);
        assert_eq!(kuwahara(&[&flat], 3, &never()).unwrap()[0], flat);
        let step = Plane::from_fn(20, 12, |x, _| if x < 10 { 0.2 } else { 0.8 });
        let out = kuwahara(&[&step], 3, &never()).unwrap();
        assert!(max_difference(&out[0], &step) < 1e-6);
    }

    #[test]
    fn kuwahara_picks_the_quietest_quadrant() {
        // Noise on the left, flat on the right: the first flat pixels ignore the noise beside them.
        let input = Plane::from_fn(16, 16, |x, y| if x < 8 { ((x + y) % 2) as f32 } else { 0.5 });
        let out = kuwahara(&[&input], 2, &never()).unwrap();
        assert!((out[0].get(8, 8) - 0.5).abs() < 1e-6);
        assert!((out[0].get(9, 3) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn anisotropic_kuwahara_keeps_flat_and_steps() {
        let flat = Plane::new(14, 12, 0.35f32);
        let settings = Anisotropic {
            radius: 4.0,
            ..Anisotropic::default()
        };
        let out = anisotropic_kuwahara(&[&flat, &flat], &settings, &never()).unwrap();
        assert!(max_difference(&out[0], &flat) < 1e-6 && max_difference(&out[1], &flat) < 1e-6);
        let step = Plane::from_fn(24, 16, |x, _| if x < 12 { 0.1 } else { 0.9 });
        let out = anisotropic_kuwahara(&[&step], &settings, &never()).unwrap();
        // Away from the edge nothing changes; at the edge the sides stay apart.
        assert!((out[0].get(3, 8) - 0.1).abs() < 1e-5 && (out[0].get(20, 8) - 0.9).abs() < 1e-5);
        assert!(out[0].get(11, 8) < 0.3 && out[0].get(12, 8) > 0.7);
    }

    #[test]
    fn denoise_keeps_flat_and_reduces_noise() {
        let flat = Plane::new(12, 12, 0.5f32);
        let out = denoise(&[&flat], &Denoise::default(), &never()).unwrap();
        assert!(max_difference(&out[0], &flat) < 1e-6);
        let clean = Plane::from_fn(40, 40, |x, _| if x < 20 { 0.2 } else { 0.8 });
        let noisy = Plane::from_fn(40, 40, |x, y| {
            clean.get(x, y) + 0.1 * (dither_base::hash::to_unit(dither_base::hash::coord(9, x, y, 0)) - 0.5)
        });
        let out = denoise(
            &[&noisy],
            &Denoise {
                strength: 0.1,
                ..Denoise::default()
            },
            &never(),
        )
        .unwrap();
        let error = |p: &Plane<f32>| -> f32 {
            p.as_slice()
                .iter()
                .zip(clean.as_slice())
                .map(|(a, b)| (a - b).abs())
                .sum()
        };
        assert!(
            error(&out[0]) < error(&noisy) * 0.7,
            "{} vs {}",
            error(&out[0]),
            error(&noisy)
        );
    }

    #[test]
    fn results_do_not_depend_on_the_thread_count() {
        let a = picture(61, 70, 11);
        let b = picture(61, 70, 12);
        let run = || {
            let c = never();
            (
                box_blur(&a, 5),
                bilateral(&[&a, &b], 2.0, 0.1, &c).unwrap(),
                guided(&a, &b, 3, 0.01),
                median(&a, 4, &c).unwrap(),
                kuwahara(&[&a, &b], 4, &c).unwrap(),
                anisotropic_kuwahara(
                    &[&a],
                    &Anisotropic {
                        radius: 3.0,
                        ..Anisotropic::default()
                    },
                    &c,
                )
                .unwrap(),
                denoise(&[&a, &b], &Denoise::default(), &c).unwrap(),
            )
        };
        assert_eq!(in_pool(1, run), in_pool(4, run));
    }

    #[test]
    fn cancelling_stops_the_slow_filters() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let input = picture(20, 20, 1);
        assert!(bilateral(&[&input], 2.0, 0.1, &cancel).is_err());
        assert!(median(&input, 2, &cancel).is_err());
        assert!(kuwahara(&[&input], 2, &cancel).is_err());
        assert!(denoise(&[&input], &Denoise::default(), &cancel).is_err());
    }
}
