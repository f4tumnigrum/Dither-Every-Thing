//! Edges and structure: Sobel and Scharr gradients, Canny, DoG and XDoG, the structure tensor and
//! edge tangent flow.
//!
//! Flow fields come back as three planes, as the engine's flow-field images carry them: the x and y
//! of a unit direction and a strength or coherence in `0..=1`. Directions are orientations: a field
//! may hold either sign of the same line.

use dither_base::par::BAND_ROWS;
use dither_base::{CancelToken, Cancelled, Plane};

use crate::sharpen::blur;
use crate::util::{bands, clamp, try_bands_stacked};

/// Which 3×3 derivative a gradient takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Operator {
    /// Sobel (1968): central differences smoothed by `[1, 2, 1]`.
    #[default]
    Sobel,
    /// Scharr (2000): smoothed by `[3, 10, 3]`, which keeps directions truer on diagonals.
    Scharr,
}

/// The x and y derivatives of `input`, in sample units per pixel: a ramp rising by 1 per pixel has a
/// gradient of 1. Edges repeat the border samples.
pub fn gradient(input: &Plane<f32>, operator: Operator) -> [Plane<f32>; 2] {
    if input.is_empty() {
        return [input.clone(), input.clone()];
    }
    // Smoothing weights of the outer and middle rows, each halved for the central difference.
    let (outer, middle) = match operator {
        Operator::Sobel => (1.0 / 8.0, 2.0 / 8.0),
        Operator::Scharr => (3.0 / 32.0, 10.0 / 32.0),
    };
    let (w, h) = (input.width() as usize, input.height() as usize);
    let planes = try_bands_stacked(
        2,
        input.width(),
        input.height(),
        BAND_ROWS,
        &CancelToken::never(),
        |first, band| {
            for (i, out) in band.chunks_mut(2 * w).enumerate() {
                let y = (first + i) as isize;
                let up = input.row(clamp(y - 1, h) as u32);
                let mid = input.row(y as u32);
                let down = input.row(clamp(y + 1, h) as u32);
                let (gx, gy) = out.split_at_mut(w);
                for x in 0..w {
                    let (l, r) = (clamp(x as isize - 1, w), clamp(x as isize + 1, w));
                    gx[x] = outer * (up[r] - up[l]) + middle * (mid[r] - mid[l]) + outer * (down[r] - down[l]);
                    gy[x] = outer * (down[l] - up[l]) + middle * (down[x] - up[x]) + outer * (down[r] - up[r]);
                }
            }
        },
    )
    .expect("never cancelled");
    let [gx, gy]: [Plane<f32>; 2] = planes.try_into().expect("two planes");
    [gx, gy]
}

/// The length of a gradient at each sample.
pub fn magnitude([gx, gy]: &[Plane<f32>; 2]) -> Plane<f32> {
    crate::util::zip(gx, gy, |x, y| (x * x + y * y).sqrt())
}

/// `tan(π/8)`, which splits gradient directions into the four Canny compares along.
const TAN_PI_8: f32 = 0.414_213_57;

/// Canny's edge detector (Canny 1986): a Gaussian blur of `sigma`, Sobel gradients, non-maximum
/// suppression so edges are one pixel wide, and hysteresis that keeps edges above `high` and the
/// edges above `low` connected to them. Thresholds are gradient magnitudes ([`gradient`] units, so a
/// step from 0 to 1 peaks near 0.5 after blurring). Returns 1 on edges and 0 elsewhere.
pub fn canny(input: &Plane<f32>, sigma: f32, low: f32, high: f32) -> Plane<f32> {
    if input.is_empty() {
        return input.clone();
    }
    let smooth = if sigma > 0.0 { blur(input, sigma) } else { input.clone() };
    let g = gradient(&smooth, Operator::Sobel);
    let m = magnitude(&g);
    let (w, h) = (input.width() as usize, input.height() as usize);
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            0.0
        } else {
            m.get(x as u32, y as u32)
        }
    };
    // Keep a sample that beats its neighbour on the negative side of the gradient and at least ties
    // the one on the positive side, so a symmetric edge keeps exactly one of its two middle pixels.
    let thin = bands(input.width(), input.height(), BAND_ROWS, |first, band| {
        for (i, out) in band.chunks_mut(w).enumerate() {
            let y = (first + i) as isize;
            for (x, o) in out.iter_mut().enumerate() {
                let x = x as isize;
                let v = at(x, y);
                if v < low || v <= 0.0 {
                    continue;
                }
                let (gx, gy) = (g[0].get(x as u32, y as u32), g[1].get(x as u32, y as u32));
                let (ax, ay) = (gx.abs(), gy.abs());
                let (minus, plus) = if ay <= TAN_PI_8 * ax {
                    ((-1, 0), (1, 0))
                } else if ax <= TAN_PI_8 * ay {
                    ((0, -1), (0, 1))
                } else if (gx > 0.0) == (gy > 0.0) {
                    ((-1, -1), (1, 1))
                } else {
                    ((-1, 1), (1, -1))
                };
                if v > at(x + minus.0, y + minus.1) && v >= at(x + plus.0, y + plus.1) {
                    *o = v;
                }
            }
        }
    });
    let mut out = Plane::new(input.width(), input.height(), 0.0f32);
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if thin.get(x as u32, y as u32) >= high && out.get(x as u32, y as u32) < 0.5 {
                out.set(x as u32, y as u32, 1.0);
                stack.push((x, y));
                while let Some((x, y)) = stack.pop() {
                    for dy in -1..=1isize {
                        for dx in -1..=1isize {
                            let (nx, ny) = (x as isize + dx, y as isize + dy);
                            if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                                continue;
                            }
                            let (nx, ny) = (nx as u32, ny as u32);
                            let v = thin.get(nx, ny);
                            if v >= low && v > 0.0 && out.get(nx, ny) < 0.5 {
                                out.set(nx, ny, 1.0);
                                stack.push((nx as usize, ny as usize));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// The difference of Gaussians `G(sigma) − tau · G(k · sigma)` (Marr and Hildreth 1980), a band-pass
/// that is negative on the dark side of edges.
pub fn dog(input: &Plane<f32>, sigma: f32, k: f32, tau: f32) -> Plane<f32> {
    let narrow = blur(input, sigma);
    let wide = blur(input, sigma * k);
    crate::util::zip(&narrow, &wide, |n, w| n - tau * w)
}

/// Settings of [`xdog`] and [`dog_lines`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xdog {
    /// The narrower Gaussian, in pixels.
    pub sigma: f32,
    /// The wider Gaussian is `k` times wider; 1.6 approximates a Laplacian of Gaussian.
    pub k: f32,
    /// How much the edges are sharpened, `p` in the paper.
    pub p: f32,
    /// Values at or above this become white.
    pub epsilon: f32,
    /// How steeply values below `epsilon` fall to black.
    pub phi: f32,
}

impl Default for Xdog {
    fn default() -> Self {
        Self {
            sigma: 1.0,
            k: 1.6,
            p: 20.0,
            epsilon: 0.5,
            phi: 10.0,
        }
    }
}

/// Winnemöller's soft threshold: 1 from `epsilon` up, falling smoothly below it.
fn soft_threshold(u: f32, epsilon: f32, phi: f32) -> f32 {
    if u >= epsilon {
        1.0
    } else {
        1.0 + libm::tanhf(phi * (u - epsilon))
    }
}

/// The extended difference of Gaussians (Winnemöller, Kyprianidis and Olsen 2012):
/// `(1 + p) G(σ) − p G(kσ)` through a soft threshold. Inputs are tones in `0..=1`; the result is
/// white paper with black lines and dark masses, in `0..=1`.
pub fn xdog(input: &Plane<f32>, settings: &Xdog) -> Plane<f32> {
    let narrow = blur(input, settings.sigma);
    let wide = blur(input, settings.sigma * settings.k);
    let p = settings.p;
    crate::util::zip(&narrow, &wide, |n, w| {
        soft_threshold((1.0 + p) * n - p * w, settings.epsilon, settings.phi)
    })
}

/// Classic DoG line drawing (Winnemöller, Olsen and Gooch 2006): [`dog`] through the soft threshold,
/// so the dark side of each edge becomes a line on white.
pub fn dog_lines(input: &Plane<f32>, sigma: f32, k: f32, tau: f32, epsilon: f32, phi: f32) -> Plane<f32> {
    dog(input, sigma, k, tau).map(|d| soft_threshold(d, epsilon, phi))
}

/// The structure tensor of `planes` summed over them: `gx²`, `gx·gy` and `gy²` from Sobel gradients,
/// each blurred by a Gaussian of `sigma` (no blur at 0). Its eigenvectors give the local orientation.
///
/// # Panics
/// If the planes differ in size or there are none.
pub fn structure_tensor(planes: &[&Plane<f32>], sigma: f32) -> [Plane<f32>; 3] {
    let first = planes.first().expect("a plane");
    assert!(
        planes
            .iter()
            .all(|p| (p.width(), p.height()) == (first.width(), first.height())),
        "planes of different sizes"
    );
    let (w, h) = (first.width(), first.height());
    let mut tensor = [
        Plane::new(w, h, 0.0f32),
        Plane::new(w, h, 0.0f32),
        Plane::new(w, h, 0.0f32),
    ];
    for plane in planes {
        let [gx, gy] = gradient(plane, Operator::Sobel);
        let [e, f, g] = &mut tensor;
        for (((e, f), g), (x, y)) in e
            .as_mut_slice()
            .iter_mut()
            .zip(f.as_mut_slice())
            .zip(g.as_mut_slice())
            .zip(gx.as_slice().iter().zip(gy.as_slice()))
        {
            *e += x * x;
            *f += x * y;
            *g += y * y;
        }
    }
    if sigma > 0.0 {
        tensor = tensor.map(|p| blur(&p, sigma));
    }
    tensor
}

/// The flow field of a structure tensor: the eigenvector of the smaller eigenvalue (the direction
/// along which values change least, along edges) as a unit vector with `x ≥ 0`, and the coherence
/// `(λ1 − λ2) / (λ1 + λ2)` in `0..=1`. Where there is no structure the direction is `(1, 0)` and the
/// coherence 0.
pub fn tangent([e, f, g]: &[Plane<f32>; 3]) -> [Plane<f32>; 3] {
    let (w, h) = (e.width(), e.height());
    let mut out = [
        Plane::new(w, h, 1.0f32),
        Plane::new(w, h, 0.0f32),
        Plane::new(w, h, 0.0f32),
    ];
    let [tx, ty, coherence] = &mut out;
    let samples = e.as_slice().iter().zip(f.as_slice()).zip(g.as_slice());
    let outputs = tx
        .as_mut_slice()
        .iter_mut()
        .zip(ty.as_mut_slice())
        .zip(coherence.as_mut_slice());
    for (((&e, &f), &g), ((tx, ty), c)) in samples.zip(outputs) {
        let d = ((e - g) * (e - g) + 4.0 * f * f).sqrt();
        let (l1, l2) = ((e + g + d) / 2.0, (e + g - d) / 2.0);
        // Two formulas for the same eigenvector; each fails where the other does not.
        let (a, b) = ((l1 - e, -f), (-f, l1 - g));
        let (na, nb) = (a.0 * a.0 + a.1 * a.1, b.0 * b.0 + b.1 * b.1);
        let (v, n) = if na >= nb { (a, na) } else { (b, nb) };
        if n <= f32::MIN_POSITIVE || l1 <= 0.0 {
            continue;
        }
        let n = n.sqrt();
        let (mut x, mut y) = (v.0 / n, v.1 / n);
        if x < 0.0 || (x <= 0.0 && y < 0.0) {
            (x, y) = (-x, -y);
        }
        *tx = x;
        *ty = y;
        *c = ((l1 - l2) / (l1 + l2)).clamp(0.0, 1.0);
    }
    out
}

/// Settings of [`etf`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Etf {
    /// Radius of the smoothing disc in pixels.
    pub radius: u32,
    /// Passes of smoothing; 2 or 3 is typical.
    pub iterations: u32,
    /// How much stronger edges steer weaker ones, `η` in the paper.
    pub eta: f32,
}

impl Default for Etf {
    fn default() -> Self {
        Self {
            radius: 5,
            iterations: 3,
            eta: 1.0,
        }
    }
}

/// Steps on each side of zero in the table of the magnitude weight.
const ETF_STEPS: usize = 512;

/// The current directions, gradient strengths and the magnitude weight table of [`etf`].
struct Field<'a> {
    tx: &'a [f32],
    ty: &'a [f32],
    strength: &'a [f32],
    weight: &'a [f32],
}

impl Field<'_> {
    /// The weighted sum of the directions at `neighbours` for a pixel with direction `(cx, cy)` and
    /// strength `cg`. Each counts by its alignment with the pixel's direction (its sign flipped to
    /// agree) and by how much stronger it is. A pixel without a direction aligns with its first
    /// neighbour that has one.
    #[inline]
    fn sum(&self, (cx, cy, cg): (f32, f32, f32), neighbours: impl Iterator<Item = usize>) -> (f32, f32) {
        let empty = cx == 0.0 && cy == 0.0;
        let mut reference = (cx, cy);
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for there in neighbours {
            let (ux, uy) = (self.tx[there], self.ty[there]);
            if ux == 0.0 && uy == 0.0 {
                continue;
            }
            if empty && reference == (0.0, 0.0) {
                reference = (ux, uy);
            }
            let index = ((self.strength[there] - cg) * ETF_STEPS as f32 + ETF_STEPS as f32 + 0.5) as usize;
            let wm = self.weight[index.min(2 * ETF_STEPS)];
            // φ · w_d is the dot product itself: its sign and its size.
            let factor = wm * (reference.0 * ux + reference.1 * uy);
            sx += factor * ux;
            sy += factor * uy;
        }
        (sx, sy)
    }
}

/// Edge tangent flow (Kang, Lee and Chui 2007): directions perpendicular to the gradient, smoothed
/// repeatedly over a disc so they follow edges coherently. Each neighbour counts by how aligned it
/// is, with its sign flipped to agree, and by how much stronger its gradient is. Where the gradient
/// vanishes the paper leaves no direction; here those pixels take the plain weighted mean of their
/// neighbours, so directions spread into flat areas.
///
/// Returns the flow field: unit directions and the gradient strength `min(1, 2 |∇|)` (1 for a full
/// step from 0 to 1). The strength uses a fixed scale rather than the image's largest gradient, so a
/// tile gives the same result as the whole. Pixels with no direction even after smoothing get
/// `(1, 0)`.
pub fn etf(input: &Plane<f32>, settings: &Etf, cancel: &CancelToken) -> Result<[Plane<f32>; 3], Cancelled> {
    let (width, height) = (input.width(), input.height());
    let [gx, gy] = gradient(input, Operator::Sobel);
    let strength = crate::util::zip(&gx, &gy, |x, y| (2.0 * (x * x + y * y).sqrt()).min(1.0));
    let mut tx = Plane::new(width, height, 0.0f32);
    let mut ty = Plane::new(width, height, 0.0f32);
    for ((tx, ty), (&x, &y)) in tx
        .as_mut_slice()
        .iter_mut()
        .zip(ty.as_mut_slice())
        .zip(gx.as_slice().iter().zip(gy.as_slice()))
    {
        let n = (x * x + y * y).sqrt();
        if n > 0.0 {
            (*tx, *ty) = (-y / n, x / n);
        }
    }
    let r = settings.radius as isize;
    let taps: Vec<(isize, isize)> = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .filter(|(dx, dy)| dx * dx + dy * dy <= r * r)
        .collect();
    let magnitude_weight: Vec<f32> = (0..=2 * ETF_STEPS)
        .map(|i| {
            let d = (i as f32 - ETF_STEPS as f32) / ETF_STEPS as f32;
            (1.0 + libm::tanhf(settings.eta * d)) / 2.0
        })
        .collect();
    let (w, h) = (width as usize, height as usize);
    let offsets: Vec<isize> = taps.iter().map(|&(dx, dy)| dy * w as isize + dx).collect();
    for _ in 0..settings.iterations {
        let (txs, tys, gs) = (tx.as_slice(), ty.as_slice(), strength.as_slice());
        let next = try_bands_stacked(2, width, height, BAND_ROWS, cancel, |first, band| {
            for (i, out) in band.chunks_mut(2 * w).enumerate() {
                let y = (first + i) as isize;
                for x in 0..w {
                    let here = y as usize * w + x;
                    let (cx, cy, cg) = (txs[here], tys[here], gs[here]);
                    let field = Field {
                        tx: txs,
                        ty: tys,
                        strength: gs,
                        weight: &magnitude_weight,
                    };
                    let inside = x as isize >= r && x as isize + r < w as isize && y >= r && y + r < h as isize;
                    let (sx, sy) = if inside {
                        field.sum((cx, cy, cg), offsets.iter().map(|&o| here.wrapping_add_signed(o)))
                    } else {
                        let x = x as isize;
                        field.sum(
                            (cx, cy, cg),
                            taps.iter().filter_map(|&(dx, dy)| {
                                let (nx, ny) = (x + dx, y + dy);
                                (nx >= 0 && ny >= 0 && nx < w as isize && ny < h as isize)
                                    .then(|| ny as usize * w + nx as usize)
                            }),
                        )
                    };
                    let n = (sx * sx + sy * sy).sqrt();
                    let (ox, oy) = if n > 0.0 { (sx / n, sy / n) } else { (cx, cy) };
                    out[x] = ox;
                    out[w + x] = oy;
                }
            }
        })?;
        let [nx, ny]: [Plane<f32>; 2] = next.try_into().expect("two planes");
        (tx, ty) = (nx, ny);
    }
    for (x, y) in tx.as_mut_slice().iter_mut().zip(ty.as_mut_slice()) {
        if *x == 0.0 && *y == 0.0 {
            *x = 1.0;
        }
    }
    Ok([tx, ty, strength])
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "these tests check exact values")]
mod tests {
    use super::*;
    use crate::util::testing::{in_pool, picture};

    #[test]
    fn gradients_of_a_ramp() {
        let ramp = Plane::from_fn(9, 7, |x, y| 0.1 * x as f32 + 0.05 * y as f32);
        for operator in [Operator::Sobel, Operator::Scharr] {
            let [gx, gy] = gradient(&ramp, operator);
            assert!((gx.get(4, 3) - 0.1).abs() < 1e-6 && (gy.get(4, 3) - 0.05).abs() < 1e-6);
            // Edges repeat the border, so the slope halves there.
            assert!((gx.get(0, 3) - 0.05).abs() < 1e-6);
        }
        let flat = Plane::new(5, 5, 0.3f32);
        assert!(
            magnitude(&gradient(&flat, Operator::Sobel))
                .as_slice()
                .iter()
                .all(|&m| m == 0.0)
        );
    }

    #[test]
    fn canny_on_a_step_gives_a_one_pixel_line() {
        let step = Plane::from_fn(24, 16, |x, _| if x < 12 { 0.0 } else { 1.0 });
        let edges = canny(&step, 1.0, 0.05, 0.15);
        for y in 0..16 {
            let row = edges.row(y);
            let on: Vec<usize> = (0..24).filter(|&x| row[x] > 0.5).collect();
            assert_eq!(on.len(), 1, "row {y}: {on:?}");
            assert!(on[0] == 11 || on[0] == 12, "row {y}: {on:?}");
        }
        assert!(
            canny(&Plane::new(8, 8, 0.5), 1.0, 0.05, 0.15)
                .as_slice()
                .iter()
                .all(|&v| v == 0.0)
        );
    }

    #[test]
    fn canny_hysteresis_follows_weak_edges_from_strong_ones() {
        // A step whose height fades along it: the faint end survives only through the strong end.
        let step = Plane::from_fn(20, 30, |x, y| if x < 10 { 0.0 } else { 1.0 - y as f32 / 40.0 });
        let joined = canny(&step, 1.0, 0.05, 0.25);
        let alone = canny(
            &Plane::from_fn(20, 30, |x, y| if x < 10 || y < 20 { 0.0 } else { 0.3 }),
            1.0,
            0.05,
            0.25,
        );
        assert!((0..30).all(|y| joined.row(y).iter().any(|&v| v > 0.5)));
        assert!(alone.as_slice().iter().all(|&v| v == 0.0));
    }

    #[test]
    fn dog_and_xdog_leave_flat_white() {
        let flat = Plane::new(12, 12, 0.8f32);
        assert!(dog(&flat, 1.0, 1.6, 1.0).as_slice().iter().all(|v| v.abs() < 1e-5));
        assert!(xdog(&flat, &Xdog::default()).as_slice().iter().all(|&v| v == 1.0));
        let step = Plane::from_fn(30, 8, |x, _| if x < 15 { 0.6 } else { 0.9 });
        let lines = xdog(&step, &Xdog::default());
        // White away from the edge, dark on its dark side.
        assert!(lines.get(3, 4) == 1.0 && lines.get(27, 4) == 1.0);
        assert!(lines.get(14, 4) < 0.2, "{}", lines.get(14, 4));
        let classic = dog_lines(&step, 1.0, 1.6, 0.98, 0.0, 100.0);
        assert!(classic.get(3, 4) == 1.0 && classic.get(14, 4) < 0.5);
    }

    #[test]
    fn tensor_finds_the_orientation_of_lines() {
        // Vertical stripes: values change along x, so the tangent is vertical.
        let stripes = Plane::from_fn(20, 20, |x, _| if (x / 3) % 2 == 0 { 0.0 } else { 1.0 });
        let flow = tangent(&structure_tensor(&[&stripes], 2.0));
        assert!(flow[0].get(10, 10).abs() < 1e-3 && (flow[1].get(10, 10) - 1.0).abs() < 1e-3);
        assert!(flow[2].get(10, 10) > 0.99);
        // Diagonal stripes.
        let diagonal = Plane::from_fn(30, 30, |x, y| if ((x + y) / 3) % 2 == 0 { 0.0 } else { 1.0 });
        let flow = tangent(&structure_tensor(&[&diagonal], 2.0));
        let (x, y) = (flow[0].get(15, 15), flow[1].get(15, 15));
        assert!(
            (x - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-2 && (y + x).abs() < 1e-2,
            "{x} {y}"
        );
        let flat = tangent(&structure_tensor(&[&Plane::new(6, 6, 0.5)], 1.0));
        assert!(flat[0].as_slice().iter().all(|&v| v == 1.0) && flat[2].as_slice().iter().all(|&v| v == 0.0));
    }

    #[test]
    fn etf_on_a_straight_edge_points_along_it() {
        let step = Plane::from_fn(32, 24, |x, _| if x < 16 { 0.1 } else { 0.9 });
        let [tx, ty, strength] = etf(&step, &Etf::default(), &CancelToken::never()).unwrap();
        for y in 0..24 {
            for x in 0..32 {
                let (a, b) = (tx.get(x, y), ty.get(x, y));
                assert!((a * a + b * b - 1.0).abs() < 1e-4, "unit at {x},{y}");
                assert!(b.abs() > 0.999, "vertical at {x},{y}: {a} {b}");
            }
        }
        assert!(strength.get(15, 5) > 0.7 && strength.get(2, 5) == 0.0);
        // A diagonal edge.
        let diagonal = Plane::from_fn(32, 32, |x, y| if x > y { 0.9 } else { 0.1 });
        let [tx, ty, _] = etf(&diagonal, &Etf::default(), &CancelToken::never()).unwrap();
        let (a, b) = (tx.get(16, 16), ty.get(16, 16));
        assert!((a.abs() - b.abs()).abs() < 1e-2 && a * b > 0.0, "{a} {b}");
    }

    #[test]
    fn edges_do_not_depend_on_the_thread_count() {
        let a = picture(45, 77, 4);
        let run = || {
            (
                gradient(&a, Operator::Scharr),
                canny(&a, 1.0, 0.02, 0.06),
                xdog(&a, &Xdog::default()),
                tangent(&structure_tensor(&[&a], 2.0)),
                etf(&a, &Etf::default(), &CancelToken::never()).unwrap(),
            )
        };
        assert_eq!(in_pool(1, run), in_pool(4, run));
    }
}
