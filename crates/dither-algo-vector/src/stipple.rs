//! Weighted Voronoi stippling (Secord 2002, "Weighted Voronoi Stippling", NPAR).
//!
//! Points start where a density-proportional draw puts them, then Lloyd's method moves each to
//! the density-weighted centroid of its Voronoi cell until the points settle. The Voronoi diagram
//! is an exact nearest-site raster: the image is cut into tiles, each tile gathers the few sites
//! that can be nearest to any of its pixels, and every pixel picks among those. Ties go to the
//! lower index, so the diagram, and therefore the result, never depends on the thread count.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Cancelled, Plane, Point, PointSet, hash};

use crate::Error;
use crate::density::Density;
use crate::geom::P2;
use crate::grid::Grid;
use crate::rng::{Stream, unit_f64};

/// No site: a pixel the labelling skipped because it holds no ink.
const NONE: u32 = u32::MAX;

/// How big each dot is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DotSize {
    /// Every dot this radius, in density pixels.
    Fixed(f32),
    /// From `min` on paper to `max` at full density, by the density under the dot.
    Density { min: f32, max: f32 },
}

impl DotSize {
    pub(crate) fn radius(self, density: &Density, x: f32, y: f32) -> f32 {
        match self {
            Self::Fixed(r) => r,
            Self::Density { min, max } => min + (max - min) * density.at(x, y),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StippleOptions {
    /// How many points to place.
    pub count: usize,
    /// The most Lloyd iterations.
    pub iterations: u32,
    /// Stop once no point moves farther than this in an iteration, in density pixels.
    pub tolerance: f32,
    pub dot: DotSize,
    pub seed: u64,
    /// The Voronoi raster gets at least this many inked pixels per point; small images are
    /// upsampled to reach it, so cells stay well resolved.
    pub pixels_per_point: f32,
    /// Report progress every this many iterations (and after the last).
    pub report_every: u32,
}

impl Default for StippleOptions {
    fn default() -> Self {
        Self {
            count: 4000,
            iterations: 40,
            tolerance: 0.02,
            dot: DotSize::Fixed(1.0),
            seed: 0,
            pixels_per_point: 40.0,
            report_every: 4,
        }
    }
}

/// A look at stippling in progress.
#[derive(Debug)]
pub struct Progress<'a> {
    /// Iterations done.
    pub iteration: u32,
    pub iterations: u32,
    /// The energy before the latest iteration's move.
    pub energy: f64,
    /// The farthest any point moved in the latest iteration, in density pixels.
    pub moved: f32,
    pub points: &'a PointSet,
}

/// What stippling made.
#[derive(Debug, Clone, PartialEq)]
pub struct Stippling {
    pub points: PointSet,
    /// Iterations run.
    pub iterations: u32,
    /// The final energy, in density pixels.
    pub energy: f64,
}

/// The Voronoi diagram of `sites` over a `width × height` raster: for each pixel center, the
/// index of the nearest site (lowest index on ties), or `u32::MAX` without sites.
pub fn voronoi(width: u32, height: u32, sites: &[[f32; 2]], cancel: &CancelToken) -> Result<Plane<u32>, Cancelled> {
    let mut labels = vec![NONE; width as usize * height as usize];
    label(&mut labels, width as usize, sites, None, cancel)?;
    Ok(Plane::from_vec(width, height, labels).expect("sized to the raster"))
}

/// Lloyd's energy of `sites`: the density-weighted sum over pixels of the squared distance to the
/// nearest site. Each Lloyd step lowers it or leaves it.
pub fn energy(density: &Density, sites: &[[f32; 2]], cancel: &CancelToken) -> Result<f64, Cancelled> {
    let mut labels = vec![NONE; density.plane().len()];
    let width = density.width() as usize;
    label(&mut labels, width, sites, Some(density.plane().as_slice()), cancel)?;
    Ok(accumulate(&labels, density.plane().as_slice(), width, sites).energy)
}

/// One Lloyd iteration over `density`: every site moves to the weighted centroid of its cell, and
/// sites whose cells hold no ink move to a density-proportional draw from `seed`. Returns the
/// energy before the move and the farthest move.
pub fn lloyd_step(
    density: &Density,
    sites: &mut [[f32; 2]],
    seed: u64,
    cancel: &CancelToken,
) -> Result<(f64, f32), Cancelled> {
    let mut labels = vec![NONE; density.plane().len()];
    step(density, sites, &mut labels, seed, cancel)
}

fn step(
    density: &Density,
    sites: &mut [[f32; 2]],
    labels: &mut [u32],
    seed: u64,
    cancel: &CancelToken,
) -> Result<(f64, f32), Cancelled> {
    let width = density.width() as usize;
    let values = density.plane().as_slice();
    label(labels, width, sites, Some(values), cancel)?;
    let cells = accumulate(labels, values, width, sites);
    let sampler = density.sampler();
    let mut stream = Stream::new(seed);
    let mut moved = 0.0f32;
    for (i, site) in sites.iter_mut().enumerate() {
        let next = if cells.mass[i] > 0.0 {
            [
                (cells.sum_x[i] / cells.mass[i]) as f32,
                (cells.sum_y[i] / cells.mass[i]) as f32,
            ]
        } else if let Some(sampler) = &sampler {
            sampler.sample(&mut stream)
        } else {
            *site
        };
        moved = moved.max(crate::geom::dist(*site, next));
        *site = next;
    }
    Ok((cells.energy, moved))
}

/// Per-site sums over the pixels each site owns.
struct Cells {
    mass: Vec<f64>,
    sum_x: Vec<f64>,
    sum_y: Vec<f64>,
    energy: f64,
}

/// Sums mass, first moments and energy in raster order, so the totals have one fixed order.
fn accumulate(labels: &[u32], density: &[f32], width: usize, sites: &[P2]) -> Cells {
    let n = sites.len();
    let mut cells = Cells {
        mass: vec![0.0; n],
        sum_x: vec![0.0; n],
        sum_y: vec![0.0; n],
        energy: 0.0,
    };
    for (i, (&s, &d)) in labels.iter().zip(density).enumerate() {
        if d <= 0.0 || s == NONE {
            continue;
        }
        let m = f64::from(d);
        let x = (i % width) as f64 + 0.5;
        let y = (i / width) as f64 + 0.5;
        let s = s as usize;
        cells.mass[s] += m;
        cells.sum_x[s] += m * x;
        cells.sum_y[s] += m * y;
        let (dx, dy) = (x - f64::from(sites[s][0]), y - f64::from(sites[s][1]));
        cells.energy += m * (dx * dx + dy * dy);
    }
    cells
}

/// The tile side for a raster of `pixels` and `sites`: about one site spacing.
fn tile_size(pixels: usize, sites: usize) -> usize {
    let spacing = (pixels as f64 / sites.max(1) as f64).sqrt();
    (spacing.round() as usize).clamp(4, 32)
}

/// Labels each pixel with its nearest site, skipping pixels where `skip` is 0.
fn label(
    labels: &mut [u32],
    width: usize,
    sites: &[P2],
    skip: Option<&[f32]>,
    cancel: &CancelToken,
) -> Result<(), Cancelled> {
    if sites.is_empty() || width == 0 {
        labels.fill(NONE);
        return Ok(());
    }
    let grid = Grid::new(sites, 2.0);
    let tile = tile_size(labels.len(), sites.len());
    try_for_each_band(labels, width, tile, |first, band| {
        cancel.check()?;
        let rows = band.len() / width;
        let mut candidates = Vec::new();
        for x0 in (0..width).step_by(tile) {
            let x1 = (x0 + tile).min(width);
            let inked = |r: usize, x: usize| skip.is_none_or(|d| d[(first + r) * width + x] > 0.0);
            if skip.is_some() && !(0..rows).any(|r| (x0..x1).any(|x| inked(r, x))) {
                for r in 0..rows {
                    band[r * width + x0..r * width + x1].fill(NONE);
                }
                continue;
            }
            gather(&grid, [x0, first], [x1, first + rows], &mut candidates);
            for r in 0..rows {
                let y = (first + r) as f32 + 0.5;
                for x in x0..x1 {
                    let out = &mut band[r * width + x];
                    if !inked(r, x) {
                        *out = NONE;
                        continue;
                    }
                    let px = x as f32 + 0.5;
                    let (mut best, mut best_d) = (NONE, f32::INFINITY);
                    for &(i, sx, sy) in &candidates {
                        let (dx, dy) = (px - sx, y - sy);
                        let d = dx * dx + dy * dy;
                        if d < best_d {
                            best_d = d;
                            best = i;
                        }
                    }
                    *out = best;
                }
            }
        }
        Ok(())
    })
}

/// The sites that can be nearest to some pixel center in the tile `lo..hi`, sorted by index.
///
/// If `M` is the smallest farthest-distance from any site to the tile, a pixel's nearest site is
/// within `M` of that pixel, so only sites whose nearest distance to the tile is at most `M` can
/// win anywhere in it.
fn gather(grid: &Grid, lo: [usize; 2], hi: [usize; 2], out: &mut Vec<(u32, f32, f32)>) {
    out.clear();
    let a = [lo[0] as f32 + 0.5, lo[1] as f32 + 0.5];
    let b = [hi[0] as f32 - 0.5, hi[1] as f32 - 0.5];
    let center = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let half = ((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).sqrt() * 0.5;
    let Some((_, d2)) = grid.nearest(center, |_| true) else {
        return;
    };
    let bound = d2.sqrt() + half;
    let far2 = |p: P2| {
        let dx = (p[0] - a[0]).abs().max((p[0] - b[0]).abs());
        let dy = (p[1] - a[1]).abs().max((p[1] - b[1]).abs());
        dx * dx + dy * dy
    };
    let near2 = |p: P2| {
        let dx = (a[0] - p[0]).max(p[0] - b[0]).max(0.0);
        let dy = (a[1] - p[1]).max(p[1] - b[1]).max(0.0);
        dx * dx + dy * dy
    };
    let mut best_far = f32::INFINITY;
    grid.within(center, bound + half + 1e-3, |i, _| {
        let p = grid.pos(i);
        best_far = best_far.min(far2(p));
        out.push((i, p[0], p[1]));
    });
    // A little slack, so rounding in the bounds never drops the true nearest site.
    let limit = best_far * (1.0 + 1e-5) + 1e-4;
    out.retain(|&(_, x, y)| near2([x, y]) <= limit);
    out.sort_unstable_by_key(|c| c.0);
}

/// The Lloyd relaxation shared by one-color and multi-color stippling, on a raster that may be
/// finer than the density.
struct Relaxation {
    raster: Density,
    factor: u32,
    sites: Vec<P2>,
    labels: Vec<u32>,
}

impl Relaxation {
    fn new(density: &Density, options: &StippleOptions) -> Option<Self> {
        let inked = density.plane().as_slice().iter().filter(|&&d| d > 0.0).count();
        if options.count == 0 || inked == 0 {
            return None;
        }
        let want = f64::from(options.pixels_per_point.max(1.0)) * options.count as f64 / inked as f64;
        let room = 16.0e6 / (density.plane().len().max(1) as f64);
        let factor = want.sqrt().ceil().min(room.sqrt().floor()).clamp(1.0, 8.0) as u32;
        let raster = density.upsample(factor);
        let sampler = raster.sampler()?;
        let mut stream = Stream::new(hash::derive(options.seed, 0x5717));
        let sites = (0..options.count).map(|_| sampler.sample(&mut stream)).collect();
        let labels = vec![NONE; raster.plane().len()];
        Some(Self {
            raster,
            factor,
            sites,
            labels,
        })
    }

    fn run(
        &mut self,
        density: &Density,
        options: &StippleOptions,
        colors: &dyn Fn(&Self) -> Vec<u16>,
        progress: &mut dyn FnMut(&Progress<'_>) -> bool,
        cancel: &CancelToken,
    ) -> Result<(u32, f64), Error> {
        let f = self.factor as f32;
        let every = options.report_every.max(1);
        let mut energy = 0.0;
        let mut done = 0;
        for iteration in 0..options.iterations {
            let seed = hash::derive(options.seed, u64::from(iteration) + 1);
            let (e, moved) = step(&self.raster, &mut self.sites, &mut self.labels, seed, cancel)?;
            energy = e / f64::from(f * f * f * f);
            done = iteration + 1;
            let moved = moved / f;
            let last = done == options.iterations || moved < options.tolerance;
            if done % every == 0 || last {
                let points = self.points(density, options.dot, &colors(self));
                let report = Progress {
                    iteration: done,
                    iterations: options.iterations,
                    energy,
                    moved,
                    points: &points,
                };
                if !progress(&report) {
                    break;
                }
            }
            if moved < options.tolerance {
                break;
            }
        }
        Ok((done, energy))
    }

    fn points(&self, density: &Density, dot: DotSize, colors: &[u16]) -> PointSet {
        let f = self.factor as f32;
        let points = self
            .sites
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (x, y) = (s[0] / f, s[1] / f);
                Point {
                    x,
                    y,
                    radius: dot.radius(density, x, y),
                    color: colors.get(i).copied().unwrap_or(0),
                }
            })
            .collect();
        PointSet {
            width: density.width() as f32,
            height: density.height() as f32,
            points,
        }
    }
}

fn empty(density: &Density) -> Stippling {
    Stippling {
        points: PointSet {
            width: density.width() as f32,
            height: density.height() as f32,
            points: Vec::new(),
        },
        iterations: 0,
        energy: 0.0,
    }
}

/// Stipples `density` with `options.count` points. `progress` sees the points every
/// `report_every` iterations and stops the relaxation by returning false.
pub fn stipple(
    density: &Density,
    options: &StippleOptions,
    progress: &mut dyn FnMut(&Progress<'_>) -> bool,
    cancel: &CancelToken,
) -> Result<Stippling, Error> {
    let Some(mut relax) = Relaxation::new(density, options) else {
        return Ok(empty(density));
    };
    let (iterations, energy) = relax.run(density, options, &|_| Vec::new(), progress, cancel)?;
    Ok(Stippling {
        points: relax.points(density, options.dot, &[]),
        iterations,
        energy,
    })
}

/// Multi-color stippling: one relaxation over the combined ink, so dots of every color share one
/// even spacing, then each dot takes an ink with probability proportional to how much of that ink
/// its cell holds. [`Point::color`] is the index into `inks`.
pub fn color_stipples(
    inks: &[Density],
    options: &StippleOptions,
    progress: &mut dyn FnMut(&Progress<'_>) -> bool,
    cancel: &CancelToken,
) -> Result<Stippling, Error> {
    let Some(first) = inks.first() else {
        return Err(Error::Invalid("no inks".into()));
    };
    let (w, h) = (first.width(), first.height());
    if inks.iter().any(|d| (d.width(), d.height()) != (w, h)) {
        return Err(Error::Invalid("ink planes of different sizes".into()));
    }
    let total = Plane::from_fn(w, h, |x, y| {
        inks.iter().map(|d| d.plane().get(x, y)).sum::<f32>().min(1.0)
    });
    let total = Density::from_plane(&total);
    let Some(mut relax) = Relaxation::new(&total, options) else {
        return Ok(empty(&total));
    };
    let seed = options.seed;
    let colors = |r: &Relaxation| assign_inks(r, inks, seed);
    let (iterations, energy) = relax.run(&total, options, &colors, progress, cancel)?;
    let width = relax.raster.width() as usize;
    label(
        &mut relax.labels,
        width,
        &relax.sites,
        Some(relax.raster.plane().as_slice()),
        cancel,
    )?;
    let colors = assign_inks(&relax, inks, seed);
    Ok(Stippling {
        points: relax.points(&total, options.dot, &colors),
        iterations,
        energy,
    })
}

/// Picks each site's ink by the ink masses in its cell, with a seeded draw per site.
fn assign_inks(relax: &Relaxation, inks: &[Density], seed: u64) -> Vec<u16> {
    let k = inks.len();
    let n = relax.sites.len();
    let width = relax.raster.width() as usize;
    let f = relax.factor as f32;
    let mut mass = vec![0.0f64; n * k];
    for (i, &s) in relax.labels.iter().enumerate() {
        if s == NONE {
            continue;
        }
        let x = ((i % width) as f32 + 0.5) / f;
        let y = ((i / width) as f32 + 0.5) / f;
        for (c, ink) in inks.iter().enumerate() {
            mass[s as usize * k + c] += f64::from(ink.at(x, y));
        }
    }
    (0..n)
        .map(|s| {
            let cell = &mass[s * k..(s + 1) * k];
            let sum: f64 = cell.iter().sum();
            let mut target = unit_f64(hash::coord(seed ^ 0x00c0_104b, s as u32, 0, 0)) * sum;
            for (c, &m) in cell.iter().enumerate() {
                if target < m {
                    return c as u16;
                }
                target -= m;
            }
            cell.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map_or(0, |(c, _)| c as u16)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Density {
        Density::from_plane(&Plane::from_fn(w, h, |x, _| 1.0 - x as f32 / w as f32))
    }

    #[test]
    fn voronoi_matches_brute_force() {
        let mut s = Stream::new(9);
        let sites: Vec<P2> = (0..60).map(|_| [s.unit() * 50.0, s.unit() * 30.0]).collect();
        let labels = voronoi(50, 30, &sites, &CancelToken::never()).unwrap();
        for y in 0..30 {
            for x in 0..50 {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let mut best = (f32::INFINITY, 0u32);
                for (i, &q) in sites.iter().enumerate() {
                    let d = crate::geom::dist2(p, q);
                    if d < best.0 {
                        best = (d, i as u32);
                    }
                }
                assert_eq!(labels.get(x, y), best.1, "pixel {x},{y}");
            }
        }
    }

    #[test]
    fn lloyd_lowers_the_energy_every_step() {
        let density = gradient(64, 48);
        let sampler = density.sampler().unwrap();
        let mut stream = Stream::new(1);
        let mut sites: Vec<P2> = (0..80).map(|_| sampler.sample(&mut stream)).collect();
        let cancel = CancelToken::never();
        let mut last = energy(&density, &sites, &cancel).unwrap();
        let first = last;
        for i in 0..12 {
            let (before, _) = lloyd_step(&density, &mut sites, i, &cancel).unwrap();
            assert!((before - last).abs() <= 1e-9 * last.max(1.0));
            let now = energy(&density, &sites, &cancel).unwrap();
            assert!(now <= last * (1.0 + 1e-9), "step {i}: {now} > {last}");
            last = now;
        }
        assert!(last < first * 0.8, "{first} → {last}");
    }

    #[test]
    fn count_and_progress() {
        let density = gradient(40, 40);
        let options = StippleOptions {
            count: 150,
            iterations: 9,
            report_every: 3,
            tolerance: 0.0,
            ..StippleOptions::default()
        };
        let mut reports = Vec::new();
        let result = stipple(
            &density,
            &options,
            &mut |p| {
                reports.push((p.iteration, p.points.points.len()));
                true
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(result.points.points.len(), 150);
        assert_eq!(reports, vec![(3, 150), (6, 150), (9, 150)]);
        let stopped = stipple(&density, &options, &mut |_| false, &CancelToken::never()).unwrap();
        assert_eq!(stopped.iterations, 3);
    }

    #[test]
    fn colors_follow_their_inks() {
        let left = Density::from_plane(&Plane::from_fn(48, 24, |x, _| if x < 24 { 0.8 } else { 0.0 }));
        let right = Density::from_plane(&Plane::from_fn(48, 24, |x, _| if x >= 24 { 0.8 } else { 0.0 }));
        let options = StippleOptions {
            count: 120,
            iterations: 6,
            ..StippleOptions::default()
        };
        let result = color_stipples(&[left, right], &options, &mut |_| true, &CancelToken::never()).unwrap();
        let wrong = result
            .points
            .points
            .iter()
            .filter(|p| (p.x < 23.0 && p.color != 0) || (p.x > 25.0 && p.color != 1))
            .count();
        assert!(wrong <= 3, "{wrong} dots on the wrong side");
    }

    #[test]
    fn same_seed_same_points() {
        let density = gradient(30, 30);
        let options = StippleOptions {
            count: 50,
            iterations: 5,
            seed: 4,
            ..StippleOptions::default()
        };
        let a = stipple(&density, &options, &mut |_| true, &CancelToken::never()).unwrap();
        let b = stipple(&density, &options, &mut |_| true, &CancelToken::never()).unwrap();
        assert_eq!(a, b);
    }
}
