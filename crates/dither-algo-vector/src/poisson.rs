//! Poisson-disk sampling with a radius that follows density: the fast alternative to Lloyd
//! stippling, one pass with no iterations.
//!
//! Bridson's algorithm (Bridson 2007, "Fast Poisson Disk Sampling in Arbitrary Dimensions") with a
//! radius per point (as in Dunbar and Humphreys 2006): two points may not be closer than the larger
//! of their radii, and a point at density `d` gets radius `r / √d`, so point density is
//! proportional to ink. Above `max_radius` the disk stops growing and points are thinned at random
//! instead, so light tones keep the right count. Fronts start from a coarse lattice in raster order,
//! so regions separated by paper are all reached.

use dither_base::{CancelToken, Point, PointSet, hash};

use crate::Error;
use crate::density::Density;
use crate::geom::dist2;
use crate::grid::Dynamic;
use crate::rng::Stream;
use crate::stipple::DotSize;

#[derive(Debug, Clone, PartialEq)]
pub struct PoissonOptions {
    /// The spacing at full density, in density pixels.
    pub radius: f32,
    /// The largest spacing; lighter tones are thinned at random beyond it.
    pub max_radius: f32,
    /// Candidates tried around each point before it is retired (Bridson's k).
    pub attempts: u32,
    pub dot: DotSize,
    pub seed: u64,
    /// Stop after this many points.
    pub limit: usize,
}

impl Default for PoissonOptions {
    fn default() -> Self {
        Self {
            radius: 2.0,
            max_radius: 24.0,
            attempts: 24,
            dot: DotSize::Fixed(1.0),
            seed: 0,
            limit: 1_000_000,
        }
    }
}

/// Points of radii in `radius·2^c ..= radius·2^(c+1)` for one class `c`, bucketed by that size,
/// so a query looks at a few cells per class whatever the mix of radii.
struct Class {
    grid: Dynamic,
    /// The largest radius in the class.
    reach: f32,
    /// Index into the sampler's points for each point in `grid`.
    global: Vec<u32>,
}

struct Sampler<'a> {
    density: &'a Density,
    radius: f32,
    max_radius: f32,
    classes: Vec<Class>,
    radii: Vec<f32>,
    points: Vec<[f32; 2]>,
}

impl Sampler<'_> {
    /// The disk radius at `p`, or `None` where nothing may go.
    fn radius_at(&self, p: [f32; 2]) -> Option<f32> {
        let d = self.density.at(p[0], p[1]);
        (d > 1e-6).then(|| (self.radius / d.sqrt()).min(self.max_radius))
    }

    /// Whether a point of radius `r` at `p` keeps clear of every point so far.
    fn clear(&self, p: [f32; 2], r: f32) -> bool {
        let (radii, points) = (&self.radii, &self.points);
        self.classes.iter().all(|class| {
            !class.grid.any_within(p, r.max(class.reach), |i| {
                let g = class.global[i as usize] as usize;
                let need = r.max(radii[g]);
                dist2(p, points[g]) < need * need
            })
        })
    }

    fn class_of(&self, r: f32) -> usize {
        let mut c = 0;
        while c + 1 < self.classes.len() && r > self.classes[c].reach {
            c += 1;
        }
        c
    }

    /// Accepts a candidate: its disk is clear, and beyond the largest disk it survives thinning.
    fn try_place(&mut self, p: [f32; 2], thin: f32) -> bool {
        let (w, h) = (self.density.width() as f32, self.density.height() as f32);
        if !(0.0..w).contains(&p[0]) || !(0.0..h).contains(&p[1]) {
            return false;
        }
        let Some(r) = self.radius_at(p) else {
            return false;
        };
        let d = self.density.at(p[0], p[1]);
        let natural = self.radius / d.sqrt();
        if natural > self.max_radius {
            let keep = (self.max_radius / natural) * (self.max_radius / natural);
            if thin >= keep {
                return false;
            }
        }
        if !self.clear(p, r) {
            return false;
        }
        let c = self.class_of(r);
        let class = &mut self.classes[c];
        class.grid.push(p);
        class.global.push(self.points.len() as u32);
        self.radii.push(r);
        self.points.push(p);
        true
    }
}

/// Samples `density` with disks whose radius follows it.
pub fn poisson(density: &Density, options: &PoissonOptions, cancel: &CancelToken) -> Result<PointSet, Error> {
    let (w, h) = (density.width() as f32, density.height() as f32);
    let radius = options.radius.max(0.25);
    let max_radius = options.max_radius.max(radius);
    let mut classes = Vec::new();
    let mut reach = radius * 2.0;
    loop {
        let reach_here = reach.min(max_radius);
        classes.push(Class {
            grid: Dynamic::new(w, h, reach_here),
            reach: reach_here,
            global: Vec::new(),
        });
        if reach >= max_radius {
            break;
        }
        reach *= 2.0;
    }
    let mut s = Sampler {
        density,
        radius,
        max_radius,
        classes,
        radii: Vec::new(),
        points: Vec::new(),
    };
    let mut stream = Stream::new(hash::derive(options.seed, 0x9015));
    let mut active: Vec<usize> = Vec::new();
    let lattice = max_radius;
    let (cols, rows) = ((w / lattice).ceil() as u32, (h / lattice).ceil() as u32);
    'seeds: for cy in 0..rows {
        cancel.check()?;
        for cx in 0..cols {
            let seed = hash::coord(options.seed, cx, cy, 0x5eed);
            let p = [
                (cx as f32 + hash::to_unit(seed)) * lattice,
                (cy as f32 + hash::to_unit(hash::derive(seed, 1))) * lattice,
            ];
            if !s.try_place(p, hash::to_unit(hash::derive(seed, 2))) {
                continue;
            }
            active.push(s.points.len() - 1);
            let mut steps = 0u32;
            while !active.is_empty() {
                steps += 1;
                if steps.is_multiple_of(4096) {
                    cancel.check()?;
                }
                if s.points.len() >= options.limit {
                    break 'seeds;
                }
                let k = stream.below(active.len());
                let i = active[k];
                let (center, r) = (s.points[i], s.radii[i]);
                let mut placed = false;
                for _ in 0..options.attempts.max(1) {
                    // Uniform in the annulus r..2r by area.
                    let u = stream.unit();
                    let dist = r * (1.0 + 3.0 * u).sqrt();
                    let angle = std::f32::consts::TAU * stream.unit();
                    let p = [
                        center[0] + dist * libm::cosf(angle),
                        center[1] + dist * libm::sinf(angle),
                    ];
                    if s.try_place(p, stream.unit()) {
                        active.push(s.points.len() - 1);
                        placed = true;
                        break;
                    }
                }
                if !placed {
                    active.swap_remove(k);
                }
            }
        }
    }
    let points = s
        .points
        .iter()
        .map(|&[x, y]| Point {
            x,
            y,
            radius: options.dot.radius(density, x, y),
            color: 0,
        })
        .collect();
    Ok(PointSet {
        width: w,
        height: h,
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::Plane;

    #[test]
    fn disks_never_overlap_and_dark_gets_more() {
        let density = Density::from_plane(&Plane::from_fn(120, 60, |x, _| if x < 60 { 0.9 } else { 0.2 }));
        let options = PoissonOptions {
            radius: 2.0,
            ..PoissonOptions::default()
        };
        let set = poisson(&density, &options, &CancelToken::never()).unwrap();
        let pts = &set.points;
        for (i, a) in pts.iter().enumerate() {
            for b in &pts[i + 1..] {
                let d = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
                assert!(d >= 2.0 - 1e-4, "{d}");
            }
        }
        let dark = pts.iter().filter(|p| p.x < 60.0).count();
        let light = pts.len() - dark;
        let ratio = dark as f32 / light.max(1) as f32;
        assert!((2.5..7.0).contains(&ratio), "{dark} vs {light}");
    }

    #[test]
    fn paper_stays_empty_and_seeds_repeat() {
        let density = Density::from_plane(&Plane::from_fn(80, 40, |x, _| if x % 40 < 10 { 1.0 } else { 0.0 }));
        let options = PoissonOptions::default();
        let a = poisson(&density, &options, &CancelToken::never()).unwrap();
        assert!(a.points.iter().all(|p| p.x % 40.0 <= 10.5));
        // Both separated stripes are reached.
        assert!(a.points.iter().any(|p| p.x < 10.0) && a.points.iter().any(|p| p.x > 40.0));
        assert_eq!(a, poisson(&density, &options, &CancelToken::never()).unwrap());
    }
}
