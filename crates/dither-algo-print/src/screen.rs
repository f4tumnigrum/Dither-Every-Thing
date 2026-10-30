//! Halftone screens: amplitude-modulated (AM) dots at a ruling and angle, and frequency-modulated
//! (FM) stochastic screens.
//!
//! An AM screen at an arbitrary angle cannot tile on the pixel grid cell by cell. Rational-tangent
//! supercells solve that: the screen is the lattice spanned by the integer vectors `(a, b)` and
//! `(-b, a)` divided into `m × m` cells, so its angle is exactly `atan(b / a)` and its frequency
//! exactly `dpi · m / √(a² + b²)`, and the whole pattern repeats on a square of
//! `(a² + b²) / gcd(a, b)` pixels (Holladay, 1980; the supercell refinement is how PostScript
//! "accurate screens" work). Ranking every pixel of that square by its spot function gives one
//! threshold per pixel, so the screen has as many grey levels as the square has pixels.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use dither_algo_halftone::{Map, Matrix, blue_noise};
use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane, ThresholdMap};

use crate::Error;

/// The shape a dot grows in, as a spot function over the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DotShape {
    #[default]
    Round,
    /// Ellipses with axes 1 : 0.6 along the screen angle, so neighbouring dots join along the angle
    /// before they join across it, which softens the midtone jump of round dots.
    Elliptical,
    Square,
    Diamond,
    /// Lines along the screen angle.
    Line,
    /// Crosses that grow along both screen axes.
    Cross,
    /// Round in the highlights, a checkerboard at 50%, round holes in the shadows: the classic
    /// PostScript Euclidean spot function.
    Euclidean,
}

/// The ratio of an elliptical dot's minor axis to its major axis.
const ELLIPSE: f64 = 0.6;

impl DotShape {
    pub const ALL: [Self; 7] = [
        Self::Round,
        Self::Elliptical,
        Self::Square,
        Self::Diamond,
        Self::Line,
        Self::Cross,
        Self::Euclidean,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::Elliptical => "elliptical",
            Self::Square => "square",
            Self::Diamond => "diamond",
            Self::Line => "line",
            Self::Cross => "cross",
            Self::Euclidean => "euclidean",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The spot function at `(u, v)`, each in `-1..=1` from the cell centre along and across the
    /// screen angle. Higher values take ink first.
    pub fn spot(self, u: f64, v: f64) -> f64 {
        let (a, b) = (u.abs(), v.abs());
        match self {
            Self::Round => 1.0 - (u * u + v * v) * 0.5,
            Self::Elliptical => 1.0 - (u * u * ELLIPSE + v * v / ELLIPSE) * 0.5,
            Self::Square => 1.0 - a.max(b),
            Self::Diamond => 1.0 - (a + b) * 0.5,
            Self::Line => 1.0 - b,
            Self::Cross => 1.0 - a.min(b),
            Self::Euclidean => {
                if a + b > 1.0 {
                    (a - 1.0) * (a - 1.0) + (b - 1.0) * (b - 1.0) - 1.0
                } else {
                    1.0 - (u * u + v * v)
                }
            }
        }
    }
}

/// What an AM screen should be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSpec {
    /// Lines (cells) per inch.
    pub lpi: f64,
    /// Device pixels per inch.
    pub dpi: f64,
    /// Degrees counter-clockwise from the x axis, as the page is seen (y up).
    pub angle: f64,
    pub shape: DotShape,
    /// The largest tile side to consider, in pixels. Larger tiles hit angle and ruling more closely.
    pub max_tile: u32,
}

impl Default for ScreenSpec {
    fn default() -> Self {
        Self {
            lpi: 60.0,
            dpi: 600.0,
            angle: 45.0,
            shape: DotShape::Round,
            max_tile: 2048,
        }
    }
}

/// How close a supercell must come to the requested angle (degrees) and ruling (relative) before
/// a smaller tile is preferred over a closer one.
const ANGLE_TOLERANCE: f64 = 0.1;
const RULING_TOLERANCE: f64 = 0.005;

/// The largest tile side: 64 million thresholds.
pub(crate) const MAX_TILE: u32 = 8192;

/// Tiles below this side are repeated to reach it, so every screen has at least 256 grey levels.
const MIN_TILE: i64 = 16;

/// What a [`Screen`] is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScreenKind {
    /// A rational-tangent supercell: `cells × cells` dots on the lattice of `vector = (a, b)`.
    Am {
        /// The ruling actually reached, exactly.
        lpi: f64,
        /// The angle actually reached, exactly, in degrees.
        angle: f64,
        vector: [i64; 2],
        cells: i64,
        shape: DotShape,
    },
    /// Blue noise grown in `dot × dot` clusters.
    Fm { dot: u32 },
}

/// A tileable halftone screen: a threshold matrix in [`dither_algo_halftone`]'s convention.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    matrix: Arc<Matrix>,
    kind: ScreenKind,
}

type Cache = Mutex<HashMap<(u64, u64, u64, DotShape, u32), Screen>>;

/// Generated AM screens. Plates of one job share a handful of screens, so the cache stays small;
/// it is cleared when it grows past [`CACHE_LIMIT`].
static CACHE: LazyLock<Cache> = LazyLock::new(Mutex::default);
const CACHE_LIMIT: usize = 32;

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

/// The angle difference wrapped into `-180..180`.
fn wrap(degrees: f64) -> f64 {
    degrees - 360.0 * libm::floor((degrees + 180.0) / 360.0)
}

/// The rank of `(x, y)` in a Bayer matrix of side `2^order` (Bayer, 1973): spreads ties between
/// cells of a supercell evenly.
fn bayer(x: u32, y: u32, order: u32) -> u32 {
    (0..order).fold(0, |rank, bit| {
        let (xb, yb) = ((x >> bit) & 1, (y >> bit) & 1);
        rank | (((xb ^ yb) << 1) | yb) << (2 * (order - 1 - bit))
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Geometry {
    a: i64,
    b: i64,
    cells: i64,
    tile: i64,
    lpi: f64,
    angle: f64,
}

/// The supercell for `spec`: the smallest tile within tolerance, else the closest one.
fn geometry(spec: &ScreenSpec) -> Result<Geometry, Error> {
    let cell = spec.dpi / spec.lpi;
    if !cell.is_finite() || cell < 2.0 {
        return Err(Error::invalid(format!(
            "{} lpi at {} dpi leaves cells under 2 pixels",
            spec.lpi, spec.dpi
        )));
    }
    if !spec.angle.is_finite() {
        return Err(Error::invalid("the screen angle is not a number"));
    }
    let max_tile = i64::from(spec.max_tile.clamp(4, MAX_TILE));
    let theta = spec.angle.to_radians();
    let (cos, sin) = (libm::cos(theta), libm::sin(theta));
    // (within tolerance, score, tile): within tolerance, the smallest tile wins; otherwise the
    // smallest error does.
    let mut best: Option<((bool, f64, i64), Geometry)> = None;
    let max_cells = (max_tile as f64 * 1.5 / cell).ceil() as i64;
    for cells in 1..=max_cells.max(1) {
        let length = cells as f64 * cell;
        let (x, y) = (length * cos, length * sin);
        for a in [libm::floor(x), libm::ceil(x)] {
            for b in [libm::floor(y), libm::ceil(y)] {
                let (a, b) = (a as i64, b as i64);
                if a == 0 && b == 0 {
                    continue;
                }
                let norm = a * a + b * b;
                let tile = norm / gcd(a, b);
                if tile > max_tile {
                    continue;
                }
                let angle = libm::atan2(b as f64, a as f64).to_degrees();
                let lpi = spec.dpi * cells as f64 / libm::sqrt(norm as f64);
                let score = (wrap(angle - spec.angle).abs() / ANGLE_TOLERANCE)
                    .max((lpi / spec.lpi - 1.0).abs() / RULING_TOLERANCE);
                let key = if score <= 1.0 {
                    (true, tile as f64, 0)
                } else {
                    (false, score, tile)
                };
                let better = best.as_ref().is_none_or(|(k, _)| match (key.0, k.0) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => key.1.total_cmp(&k.1).then(key.2.cmp(&k.2)).is_lt(),
                });
                if better {
                    best = Some((
                        key,
                        Geometry {
                            a,
                            b,
                            cells,
                            tile,
                            lpi,
                            angle,
                        },
                    ));
                }
            }
        }
    }
    let (_, mut g) = best.ok_or_else(|| Error::invalid(format!("no tile up to {max_tile} pixels fits")))?;
    // Repeat small tiles: the same angle and ruling, more grey levels.
    if g.tile < MIN_TILE {
        let k = (MIN_TILE + g.tile - 1) / g.tile;
        g.a *= k;
        g.b *= k;
        g.cells *= k;
        g.tile *= k;
    }
    Ok(g)
}

/// A spot value as fixed point, so values equal up to rounding tie exactly and fall to the tie
/// breaks.
fn quantized(v: f64) -> i64 {
    libm::round(v.clamp(-8.0, 8.0) * 1e12) as i64
}

/// The ranks of an AM supercell: rank 0 lights first, so the dot centres rank last.
///
/// Each cell ranks its own pixels by spot value (then nearness to the centre, then position), and
/// the cells take turns: every cell gets its k-th inked pixel at the same fraction of its size,
/// cells that tie going in the dispersed order of a Bayer matrix over the supercell. So at any
/// tint all dots are the same size to within a pixel, wherever they sit on the pixel grid.
fn am_ranks(g: &Geometry, shape: DotShape) -> Vec<u32> {
    let n = g.tile;
    let norm2 = 2 * (g.a * g.a + g.b * g.b);
    let order = (64 - (g.cells as u64 - 1).leading_zeros()).max(1);
    // Cell coordinates repeat with the tile on the lattice of (A, B) and (−B, A).
    let common = gcd(g.a, g.b);
    let (la, lb) = (g.cells * g.a / common, g.cells * g.b / common);
    let det = la * la + lb * lb;
    let canonical = |i: i64, j: i64| {
        let p = (i * la + j * lb).div_euclid(det);
        let q = (j * la - i * lb).div_euclid(det);
        (i - p * la + q * lb, j - p * lb - q * la)
    };
    struct Pixel {
        spot: i64,
        near: i64,
        cell: (i64, i64),
        bayer: u32,
    }
    let pixels: Vec<Pixel> = (0..n * n)
        .map(|index| {
            let (x, y) = (index % n, index / n);
            // Pixel centres in half pixels, projected on the cell axes e1 = (a, −b) (y points down
            // on the page, so the angle turns counter-clockwise as seen) and e2 = (b, a).
            let (px, py) = (2 * x + 1, 2 * y + 1);
            let s = g.cells * (px * g.a - py * g.b);
            let t = g.cells * (px * g.b + py * g.a);
            let (i, j) = (s.div_euclid(norm2), t.div_euclid(norm2));
            let u = 2.0 * s.rem_euclid(norm2) as f64 / norm2 as f64 - 1.0;
            let v = 2.0 * t.rem_euclid(norm2) as f64 / norm2 as f64 - 1.0;
            Pixel {
                spot: quantized(shape.spot(u, v)),
                near: quantized(-(u * u + v * v)),
                cell: canonical(i, j),
                bayer: bayer(i.rem_euclid(g.cells) as u32, j.rem_euclid(g.cells) as u32, order),
            }
        })
        .collect();
    // Within each cell, by spot value: lowest first.
    let mut within: Vec<usize> = (0..pixels.len()).collect();
    within.sort_unstable_by_key(|&k| (pixels[k].cell, pixels[k].spot, pixels[k].near, k));
    // (rank in cell, pixels in cell) per pixel.
    let mut fraction = vec![(0u64, 1u64); pixels.len()];
    for group in within.chunk_by(|&p, &q| pixels[p].cell == pixels[q].cell) {
        let m = group.len() as u64;
        for (r, &k) in group.iter().enumerate() {
            fraction[k] = (2 * r as u64 + 1, 2 * m);
        }
    }
    let mut global: Vec<usize> = (0..pixels.len()).collect();
    global.sort_unstable_by(|&p, &q| {
        let ((np, dp), (nq, dq)) = (fraction[p], fraction[q]);
        (u128::from(np) * u128::from(dq))
            .cmp(&(u128::from(nq) * u128::from(dp)))
            .then(pixels[q].bayer.cmp(&pixels[p].bayer))
            .then(p.cmp(&q))
    });
    let mut ranks = vec![0u32; pixels.len()];
    for (rank, &k) in global.iter().enumerate() {
        ranks[k] = rank as u32;
    }
    ranks
}

impl Screen {
    /// An AM screen for `spec`, generated once and cached.
    pub fn am(spec: &ScreenSpec) -> Result<Self, Error> {
        let key = (
            spec.lpi.to_bits(),
            spec.dpi.to_bits(),
            spec.angle.to_bits(),
            spec.shape,
            spec.max_tile,
        );
        if let Some(found) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(found.clone());
        }
        let g = geometry(spec)?;
        let n = g.tile as u32;
        let matrix = Matrix::from_ranks(n, n, &am_ranks(&g, spec.shape));
        let screen = Self {
            matrix: Arc::new(matrix),
            kind: ScreenKind::Am {
                lpi: g.lpi,
                angle: g.angle,
                vector: [g.a, g.b],
                cells: g.cells,
                shape: spec.shape,
            },
        };
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, screen.clone());
        Ok(screen)
    }

    /// An FM screen: a `size`×`size` void-and-cluster blue-noise tile (Ulichney, 1993) for `seed`,
    /// each of its pixels grown into a `dot × dot` cluster, so the smallest printed dot is `dot`
    /// pixels wide. The tile is `size · dot` pixels.
    pub fn fm(size: u32, seed: u64, dot: u32) -> Result<Self, Error> {
        if !(4..=128).contains(&size) {
            return Err(Error::invalid(format!("FM tile size {size} is outside 4 to 128")));
        }
        if !(1..=8).contains(&dot) {
            return Err(Error::invalid(format!("FM dot size {dot} is outside 1 to 8")));
        }
        let noise = blue_noise(size, seed);
        // Blue-noise thresholds are distinct, so their order is the rank.
        let mut order: Vec<usize> = (0..noise.thresholds().len()).collect();
        order.sort_unstable_by_key(|&i| noise.thresholds()[i]);
        let mut noise_rank = vec![0u32; order.len()];
        for (rank, &i) in order.iter().enumerate() {
            noise_rank[i] = rank as u32;
        }
        // Within a cluster, the centre takes ink first, so it lights last.
        let centre = (dot as f32 - 1.0) * 0.5;
        let mut inner: Vec<u32> = (0..dot * dot).collect();
        inner.sort_by(|&p, &q| {
            let d = |i: u32| {
                let (dx, dy) = ((i % dot) as f32 - centre, (i / dot) as f32 - centre);
                dx * dx + dy * dy
            };
            d(q).total_cmp(&d(p)).then(p.cmp(&q))
        });
        let mut inner_rank = vec![0u32; inner.len()];
        for (rank, &i) in inner.iter().enumerate() {
            inner_rank[i as usize] = rank as u32;
        }
        let n = size * dot;
        let ranks: Vec<u32> = (0..n * n)
            .map(|i| {
                let (x, y) = (i % n, i / n);
                let block = noise_rank[((y / dot) * size + x / dot) as usize];
                block * dot * dot + inner_rank[((y % dot) * dot + x % dot) as usize]
            })
            .collect();
        Ok(Self {
            matrix: Arc::new(Matrix::from_ranks(n, n, &ranks)),
            kind: ScreenKind::Fm { dot },
        })
    }

    pub fn kind(&self) -> ScreenKind {
        self.kind
    }

    /// The threshold matrix, for [`dither_algo_halftone::dither`].
    pub fn matrix(&self) -> &Arc<Matrix> {
        &self.matrix
    }

    /// The screen as an ordered-dithering map.
    pub fn map(&self) -> Map {
        Map::Matrix(self.matrix.clone())
    }

    /// The thresholds as a [`ThresholdMap`], for the `ThresholdMap` port.
    pub fn threshold_map(&self) -> ThresholdMap {
        let n = self.matrix.width();
        ThresholdMap {
            thresholds: Plane::from_vec(n, self.matrix.height(), self.matrix.thresholds().to_vec())
                .expect("a matrix is width × height"),
        }
    }

    /// The tile side in pixels.
    pub fn size(&self) -> u32 {
        self.matrix.width()
    }

    /// The ruling reached, for AM screens.
    pub fn lpi(&self) -> Option<f64> {
        match self.kind {
            ScreenKind::Am { lpi, .. } => Some(lpi),
            ScreenKind::Fm { .. } => None,
        }
    }

    /// The angle reached in degrees, for AM screens.
    pub fn angle(&self) -> Option<f64> {
        match self.kind {
            ScreenKind::Am { angle, .. } => Some(angle),
            ScreenKind::Fm { .. } => None,
        }
    }

    /// Screens a coverage plane to a plate: 1 where ink goes. `origin` is where the plane sits on
    /// the page, so tiles screen like the whole.
    pub fn screen(
        &self,
        coverage: &Plane<f32>,
        origin: [u32; 2],
        cancel: &CancelToken,
    ) -> Result<Plane<u8>, Cancelled> {
        let width = coverage.width() as usize;
        let mut out = Plane::new(coverage.width(), coverage.height(), 0u8);
        let matrix = &*self.matrix;
        try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                let ty = y.wrapping_add(origin[1]);
                for (x, (out, &c)) in row.iter_mut().zip(coverage.row(y)).enumerate() {
                    *out = u8::from(inked(c, matrix.at((x as u32).wrapping_add(origin[0]), ty)));
                }
            }
            Ok(())
        })?;
        Ok(out)
    }
}

/// Whether coverage `c` puts ink on a pixel with `threshold`. Exactly what ordered dithering of the
/// tone `1 − c` to black and white gives, in the same 16-bit arithmetic.
#[inline]
pub fn inked(coverage: f32, threshold: u16) -> bool {
    let tone = ((1.0 - coverage).clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
    match tone {
        0 => true,
        u16::MAX => false,
        _ => (u32::from(tone) << 16) / 65535 <= u32::from(threshold),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_functions_peak_in_the_middle() {
        for shape in DotShape::ALL {
            let centre = shape.spot(0.0, 0.0);
            assert!(centre >= shape.spot(0.9, 0.9), "{shape:?}");
            assert_eq!(DotShape::from_name(shape.name()), Some(shape));
        }
        // Euclidean turns into a checkerboard at the diamond |u| + |v| = 1.
        assert!(DotShape::Euclidean.spot(0.49, 0.5) > 0.0);
        assert!(DotShape::Euclidean.spot(0.51, 0.5) < 0.0);
    }

    #[test]
    fn zero_and_forty_five_degrees_have_small_exact_tiles() {
        let g = geometry(&ScreenSpec {
            lpi: 75.0,
            dpi: 600.0,
            angle: 0.0,
            ..ScreenSpec::default()
        })
        .unwrap();
        assert_eq!((g.b, g.angle), (0, 0.0));
        assert!((g.lpi - 75.0).abs() < 1e-9, "{g:?}");
        let g = geometry(&ScreenSpec {
            lpi: 600.0 / 8.0 / std::f64::consts::SQRT_2,
            dpi: 600.0,
            angle: 45.0,
            ..ScreenSpec::default()
        })
        .unwrap();
        assert_eq!(g.a, g.b);
        assert!((g.angle - 45.0).abs() < 1e-12);
        assert!(g.tile <= 32, "{g:?}");
    }

    #[test]
    fn fifteen_degrees_lands_within_tolerance() {
        let spec = ScreenSpec {
            lpi: 85.0,
            dpi: 600.0,
            angle: 15.0,
            ..ScreenSpec::default()
        };
        let g = geometry(&spec).unwrap();
        assert!((g.angle - 15.0).abs() <= ANGLE_TOLERANCE, "{g:?}");
        assert!((g.lpi / 85.0 - 1.0).abs() <= RULING_TOLERANCE, "{g:?}");
        assert!(g.tile <= 2048);
    }

    #[test]
    fn rejects_cells_under_two_pixels() {
        let spec = ScreenSpec {
            lpi: 400.0,
            dpi: 600.0,
            ..ScreenSpec::default()
        };
        assert!(Screen::am(&spec).is_err());
    }

    #[test]
    fn inked_matches_the_ends() {
        assert!(inked(1.0, 65535));
        assert!(inked(1.0, 0));
        assert!(!inked(0.0, 0));
        assert!(!inked(0.0, 65535));
        assert!(inked(0.5, 40000));
        assert!(!inked(0.5, 20000));
    }

    #[test]
    fn fm_clusters_are_dot_sized() {
        let screen = Screen::fm(8, 3, 2).unwrap();
        assert_eq!(screen.size(), 16);
        // At a quarter coverage every inked 2×2 block is full except at most one.
        let cancel = CancelToken::never();
        let plate = screen.screen(&Plane::new(16, 16, 0.25), [0, 0], &cancel).unwrap();
        let partial = (0..8)
            .flat_map(|by| (0..8).map(move |bx| (bx, by)))
            .filter(|&(bx, by)| {
                let inked: u32 = (0..4)
                    .map(|i| u32::from(plate.get(bx * 2 + i % 2, by * 2 + i / 2)))
                    .sum();
                inked != 0 && inked != 4
            })
            .count();
        assert!(partial <= 1, "{partial}");
    }
}
