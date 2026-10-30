//! Dithering where each cell has its own few colors: a small ordered loop and a small error
//! diffusion loop, written here so the constraint solver needs no other algorithm crate.

use dither_base::{CancelToken, Cancelled, Plane};

use super::Options;
use super::cells::Grid;
use super::cost::{pair, point};

/// How pixels are dithered inside their cells' colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Dither {
    /// Each pixel takes its cell's nearest color.
    None,
    /// An 8×8 Bayer matrix (Bayer, 1973) chooses between the two colors of the cell that best mix
    /// to the pixel, in 16-bit fixed point at absolute coordinates.
    Ordered,
    /// Floyd–Steinberg error diffusion (Floyd and Steinberg, 1976) across the whole image, each
    /// pixel choosing among its own cell's colors.
    #[default]
    Diffusion,
}

impl Dither {
    pub const ALL: [Dither; 3] = [Dither::None, Dither::Ordered, Dither::Diffusion];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ordered => "ordered",
            Self::Diffusion => "diffusion",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.name() == name)
    }
}

/// The 8×8 Bayer index matrix, built by the usual recursion `M₂ₙ = [4M, 4M+2; 4M+3, 4M+1]`.
const BAYER: [[u8; 8]; 8] = bayer();

const fn bayer() -> [[u8; 8]; 8] {
    let mut m = [[0u8; 8]; 8];
    let mut size = 1;
    while size < 8 {
        let mut y = 0;
        while y < size {
            let mut x = 0;
            while x < size {
                let v = m[y][x] * 4;
                m[y][x] = v;
                m[y][x + size] = v + 2;
                m[y + size][x] = v + 3;
                m[y + size][x + size] = v + 1;
                x += 1;
            }
            y += 1;
        }
        size *= 2;
    }
    m
}

/// The threshold at `(x, y)` in 16 bits: the centres of 64 equal steps.
#[inline]
fn threshold(x: u32, y: u32) -> u16 {
    ((u32::from(BAYER[(y % 8) as usize][(x % 8) as usize]) * 2 + 1) * 512) as u16
}

fn nearest(p: [f32; 3], palette: &[[f32; 3]], allowed: &[u8]) -> u8 {
    let mut best = (allowed[0], f32::INFINITY);
    for &i in allowed {
        let d = point(p, palette[usize::from(i)]);
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

/// The pair of allowed colors (possibly one color twice) that best mixes to `p`, and how far along
/// from the first to the second the mix is, in 16 bits.
fn mix(p: [f32; 3], palette: &[[f32; 3]], allowed: &[u8]) -> (u8, u8, u16) {
    let mut best = (allowed[0], allowed[0], f32::INFINITY);
    for (k, &i) in allowed.iter().enumerate() {
        let a = palette[usize::from(i)];
        let single = point(p, a);
        if single < best.2 {
            best = (i, i, single);
        }
        for &j in &allowed[k + 1..] {
            let c = pair(p, a, palette[usize::from(j)]);
            if c < best.2 {
                best = (i, j, c);
            }
        }
    }
    let (i, j, _) = best;
    if i == j {
        return (i, j, 0);
    }
    let (a, b) = (palette[usize::from(i)], palette[usize::from(j)]);
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let span = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let along = (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2];
    let t = (along / span).clamp(0.0, 1.0);
    (i, j, (t * 65535.0 + 0.5) as u16)
}

/// Indices for `input` (coordinates in the solver's space), each pixel from its cell's `allowed`
/// colors of `palette`, dithered as `options` say.
pub(super) fn dither(
    input: &[Plane<f32>; 3],
    palette: &[[f32; 3]],
    grid: &Grid,
    allowed: &[Vec<u8>],
    options: &Options,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let method = options.dither;
    let (width, height) = (grid.width, grid.height);
    let mut out = Plane::new(width, height, 0u8);
    match method {
        Dither::None | Dither::Ordered => {
            for y in 0..height {
                if y % 16 == 0 {
                    cancel.check()?;
                }
                let rows = [input[0].row(y), input[1].row(y), input[2].row(y)];
                let row = out.row_mut(y);
                for x in 0..width {
                    let p = rows.map(|r| r[x as usize]);
                    let colors = &allowed[grid.cell_of(x, y)];
                    row[x as usize] = if method == Dither::None {
                        nearest(p, palette, colors)
                    } else {
                        let (i, j, t) = mix(p, palette, colors);
                        if t > threshold(x, y) { j } else { i }
                    };
                }
            }
        }
        Dither::Diffusion => diffuse(input, palette, grid, allowed, options, &mut out, cancel)?,
    }
    Ok(out)
}

/// The bounding box of some palette colors, which diffused values are kept inside so that error a
/// cell cannot show does not pile up.
fn bounds(palette: &[[f32; 3]], colors: &[u8]) -> [[f32; 2]; 3] {
    let mut b = [[f32::INFINITY, f32::NEG_INFINITY]; 3];
    for &i in colors {
        let c = palette[usize::from(i)];
        for k in 0..3 {
            b[k][0] = b[k][0].min(c[k]);
            b[k][1] = b[k][1].max(c[k]);
        }
    }
    b
}

fn diffuse(
    input: &[Plane<f32>; 3],
    palette: &[[f32; 3]],
    grid: &Grid,
    allowed: &[Vec<u8>],
    options: &Options,
    out: &mut Plane<u8>,
    cancel: &CancelToken,
) -> Result<(), Cancelled> {
    let (strength, serpentine) = (options.strength, options.serpentine);
    let width = grid.width as usize;
    let boxes: Vec<[[f32; 2]; 3]> = allowed.iter().map(|colors| bounds(palette, colors)).collect();
    // Error for this row and the next, with a pixel of padding on each side.
    let mut current = vec![[0f32; 3]; width + 2];
    let mut next = vec![[0f32; 3]; width + 2];
    for y in 0..grid.height {
        if y % 16 == 0 {
            cancel.check()?;
        }
        let backwards = serpentine && y % 2 == 1;
        let rows = [input[0].row(y), input[1].row(y), input[2].row(y)];
        let row = out.row_mut(y);
        for step in 0..width {
            let x = if backwards { width - 1 - step } else { step };
            let cell = grid.cell_of(x as u32, y);
            let b = &boxes[cell];
            let e = current[x + 1];
            let mut p = [0f32; 3];
            for k in 0..3 {
                p[k] = (rows[k][x] + e[k]).clamp(b[k][0], b[k][1]);
            }
            let chosen = nearest(p, palette, &allowed[cell]);
            row[x] = chosen;
            let c = palette[usize::from(chosen)];
            let error = [0, 1, 2].map(|k| (p[k] - c[k]) * strength);
            // Floyd–Steinberg: 7/16 ahead, 3/16 behind below, 5/16 below, 1/16 ahead below.
            let (ahead, behind) = if backwards { (x, x + 2) } else { (x + 2, x) };
            for k in 0..3 {
                current[ahead][k] += error[k] * (7.0 / 16.0);
                next[behind][k] += error[k] * (3.0 / 16.0);
                next[x + 1][k] += error[k] * (5.0 / 16.0);
                next[ahead][k] += error[k] * (1.0 / 16.0);
            }
        }
        std::mem::swap(&mut current, &mut next);
        next.fill([0.0; 3]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_matrix_is_a_permutation() {
        let mut seen = [false; 64];
        for row in BAYER {
            for v in row {
                seen[usize::from(v)] = true;
            }
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(BAYER[0][..4], [0, 32, 8, 40]);
        assert_eq!(threshold(0, 0), 512);
    }

    #[test]
    fn ordered_mixes_two_colors_in_proportion() {
        let palette = [[0.0; 3], [1.0, 0.0, 0.0]];
        let grid = Grid::new(16, 16, [8, 8]);
        let allowed = vec![vec![0, 1]; grid.len()];
        for (level, expected) in [(0.25, 64), (0.5, 128), (0.75, 192)] {
            let input = [
                Plane::new(16, 16, level),
                Plane::new(16, 16, 0.0),
                Plane::new(16, 16, 0.0),
            ];
            let options = Options {
                dither: Dither::Ordered,
                ..Options::default()
            };
            let out = dither(&input, &palette, &grid, &allowed, &options, &CancelToken::never()).unwrap();
            let ones = out.as_slice().iter().filter(|&&i| i == 1).count();
            assert_eq!(ones, expected, "{level}");
        }
    }

    #[test]
    fn diffusion_keeps_the_mean_and_the_cells() {
        let palette = [[0.0; 3], [1.0; 3], [0.5, 0.0, 0.0]];
        let grid = Grid::new(32, 8, [16, 8]);
        // The left cell may use black and white, the right one only red.
        let allowed = vec![vec![0, 1], vec![2]];
        let input = [Plane::new(32, 8, 0.3), Plane::new(32, 8, 0.3), Plane::new(32, 8, 0.3)];
        let out = dither(
            &input,
            &palette,
            &grid,
            &allowed,
            &Options::default(),
            &CancelToken::never(),
        )
        .unwrap();
        let left: Vec<u8> = (0..8).flat_map(|y| out.row(y)[..16].to_vec()).collect();
        let white = left.iter().filter(|&&i| i == 1).count() as f32 / left.len() as f32;
        assert!((white - 0.3).abs() < 0.05, "{white}");
        assert!((0..8).all(|y| out.row(y)[16..].iter().all(|&i| i == 2)));
    }
}
