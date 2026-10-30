//! Grayscale morphology: erosion (local minimum), dilation (local maximum), opening and closing,
//! over a square or a disc. Works the same on images and masks. Minima and maxima are exact, so
//! results never depend on how the work is split.

use dither_base::Plane;
use dither_base::par::BAND_ROWS;

use crate::util::{bands, clamp, pad_row};

/// The neighbourhood the extremes are taken over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// `(2r + 1)²` samples; two one-dimensional passes.
    #[default]
    Square,
    /// The samples within `r` of the centre.
    Disc,
}

/// Which morphological operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Morph {
    /// Shrinks bright areas.
    Erode,
    /// Grows bright areas.
    Dilate,
    /// Erodes then dilates: removes bright specks smaller than the shape.
    Open,
    /// Dilates then erodes: fills dark gaps smaller than the shape.
    Close,
}

/// `out[i]` becomes the extreme of `src[i..i + 2k + 1]` (van Herk 1992; Gil and Werman 1993), at
/// about three comparisons per sample whatever `k` is. `src` is `2k` longer than `out`.
fn running<P: Fn(f32, f32) -> f32>(
    src: &[f32],
    k: usize,
    out: &mut [f32],
    ahead: &mut [f32],
    behind: &mut [f32],
    pick: &P,
) {
    let (m, n) = (2 * k + 1, src.len());
    for j in 0..n {
        ahead[j] = if j % m == 0 { src[j] } else { pick(ahead[j - 1], src[j]) };
    }
    for j in (0..n).rev() {
        behind[j] = if j % m == m - 1 || j == n - 1 {
            src[j]
        } else {
            pick(behind[j + 1], src[j])
        };
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = pick(behind[i], ahead[i + m - 1]);
    }
}

/// The extreme `pick` (min or max) over `shape` of radius `radius` around each sample. Edges repeat
/// the border samples.
fn extreme<P: Fn(f32, f32) -> f32 + Sync + Send>(input: &Plane<f32>, radius: u32, shape: Shape, pick: P) -> Plane<f32> {
    if radius == 0 || input.is_empty() {
        return input.clone();
    }
    let (w, h, r) = (input.width() as usize, input.height() as usize, radius as usize);
    match shape {
        Shape::Square => {
            let across = bands(input.width(), input.height(), BAND_ROWS, |first, band| {
                let mut padded = vec![0.0f32; w + 2 * r];
                let (mut ahead, mut behind) = (vec![0.0f32; w + 2 * r], vec![0.0f32; w + 2 * r]);
                for (i, out) in band.chunks_mut(w).enumerate() {
                    pad_row(input.row((first + i) as u32), r, &mut padded);
                    running(&padded, r, out, &mut ahead, &mut behind, &pick);
                }
            });
            let rows = (2 * r).max(BAND_ROWS);
            bands(input.width(), input.height(), rows, |first, band| {
                // The same running extreme down the columns, a whole row of columns at a time.
                let count = band.len() / w;
                let n = count + 2 * r;
                let m = 2 * r + 1;
                let source = |j: usize| across.row(clamp((first + j) as isize - r as isize, h) as u32);
                let mut ahead = vec![0.0f32; n * w];
                let mut behind = vec![0.0f32; n * w];
                for j in 0..n {
                    let row = source(j);
                    if j % m == 0 {
                        ahead[j * w..][..w].copy_from_slice(row);
                    } else {
                        let (done, rest) = ahead.split_at_mut(j * w);
                        for ((a, &p), &v) in rest[..w].iter_mut().zip(&done[(j - 1) * w..]).zip(row) {
                            *a = pick(p, v);
                        }
                    }
                }
                for j in (0..n).rev() {
                    let row = source(j);
                    if j % m == m - 1 || j == n - 1 {
                        behind[j * w..][..w].copy_from_slice(row);
                    } else {
                        let (head, tail) = behind.split_at_mut((j + 1) * w);
                        for ((b, &p), &v) in head[j * w..].iter_mut().zip(&tail[..w]).zip(row) {
                            *b = pick(p, v);
                        }
                    }
                }
                for (i, out) in band.chunks_mut(w).enumerate() {
                    let (b, a) = (&behind[i * w..][..w], &ahead[(i + m - 1) * w..][..w]);
                    for ((o, &b), &a) in out.iter_mut().zip(b).zip(a) {
                        *o = pick(b, a);
                    }
                }
            })
        }
        Shape::Disc => {
            // Each row of the disc is a run of its own half-width.
            let halves: Vec<usize> = (0..=r)
                .map(|dy| {
                    let mut k = ((r * r - dy * dy) as f64).sqrt() as usize;
                    while (k + 1) * (k + 1) + dy * dy <= r * r {
                        k += 1;
                    }
                    while k * k + dy * dy > r * r {
                        k -= 1;
                    }
                    k
                })
                .collect();
            bands(input.width(), input.height(), BAND_ROWS, |first, band| {
                let mut padded = vec![0.0f32; w + 2 * r];
                let (mut ahead, mut behind) = (vec![0.0f32; w + 2 * r], vec![0.0f32; w + 2 * r]);
                let mut run = vec![0.0f32; w];
                for (i, out) in band.chunks_mut(w).enumerate() {
                    let y = (first + i) as isize;
                    for dy in -(r as isize)..=r as isize {
                        let k = halves[dy.unsigned_abs()];
                        let row = input.row(clamp(y + dy, h) as u32);
                        let len = w + 2 * k;
                        pad_row(row, k, &mut padded[..len]);
                        running(
                            &padded[..len],
                            k,
                            &mut run,
                            &mut ahead[..len],
                            &mut behind[..len],
                            &pick,
                        );
                        if dy == -(r as isize) {
                            out.copy_from_slice(&run);
                        } else {
                            for (o, &v) in out.iter_mut().zip(&run) {
                                *o = pick(*o, v);
                            }
                        }
                    }
                }
            })
        }
    }
}

/// The local minimum over `shape`.
pub fn erode(input: &Plane<f32>, radius: u32, shape: Shape) -> Plane<f32> {
    extreme(input, radius, shape, f32::min)
}

/// The local maximum over `shape`.
pub fn dilate(input: &Plane<f32>, radius: u32, shape: Shape) -> Plane<f32> {
    extreme(input, radius, shape, f32::max)
}

/// Applies `op` with a structuring element of `shape` and `radius`.
pub fn morphology(input: &Plane<f32>, op: Morph, radius: u32, shape: Shape) -> Plane<f32> {
    match op {
        Morph::Erode => erode(input, radius, shape),
        Morph::Dilate => dilate(input, radius, shape),
        Morph::Open => dilate(&erode(input, radius, shape), radius, shape),
        Morph::Close => erode(&dilate(input, radius, shape), radius, shape),
    }
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "these tests check exact values")]
mod tests {
    use super::*;
    use crate::util::testing::{in_pool, picture};

    /// The extreme by brute force.
    fn plain(input: &Plane<f32>, radius: u32, shape: Shape, max: bool) -> Plane<f32> {
        let r = radius as isize;
        let (w, h) = (input.width() as usize, input.height() as usize);
        Plane::from_fn(input.width(), input.height(), |x, y| {
            let mut best = if max { f32::NEG_INFINITY } else { f32::INFINITY };
            for dy in -r..=r {
                for dx in -r..=r {
                    if shape == Shape::Disc && dx * dx + dy * dy > r * r {
                        continue;
                    }
                    let v = input.get(clamp(x as isize + dx, w) as u32, clamp(y as isize + dy, h) as u32);
                    best = if max { best.max(v) } else { best.min(v) };
                }
            }
            best
        })
    }

    #[test]
    fn matches_brute_force() {
        let input = picture(29, 53, 7);
        for shape in [Shape::Square, Shape::Disc] {
            for radius in [1, 2, 5, 17] {
                assert_eq!(
                    erode(&input, radius, shape),
                    plain(&input, radius, shape, false),
                    "{shape:?} {radius}"
                );
                assert_eq!(
                    dilate(&input, radius, shape),
                    plain(&input, radius, shape, true),
                    "{shape:?} {radius}"
                );
            }
        }
    }

    #[test]
    fn opening_removes_specks_and_closing_fills_holes() {
        let mut specks = Plane::new(20, 20, 0.0f32);
        specks.set(5, 5, 1.0);
        for y in 10..16 {
            for x in 10..16 {
                specks.set(x, y, 1.0);
            }
        }
        let opened = morphology(&specks, Morph::Open, 1, Shape::Square);
        assert!(opened.get(5, 5) == 0.0 && opened.get(12, 12) == 1.0 && opened.get(10, 10) == 1.0);
        let holes = specks.map(|v| 1.0 - v);
        let closed = morphology(&holes, Morph::Close, 1, Shape::Disc);
        assert!(closed.get(5, 5) == 1.0 && closed.get(12, 12) == 0.0);
        let flat = Plane::new(7, 7, 0.4f32);
        assert_eq!(morphology(&flat, Morph::Close, 3, Shape::Disc), flat);
    }

    #[test]
    fn does_not_depend_on_the_thread_count() {
        let input = picture(40, 90, 2);
        let run = || (erode(&input, 6, Shape::Square), dilate(&input, 4, Shape::Disc));
        assert_eq!(in_pool(1, run), in_pool(4, run));
    }
}
