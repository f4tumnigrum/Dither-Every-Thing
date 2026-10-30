//! Where marks go: ink density from tone, and sampling positions in proportion to it.

use dither_base::Plane;

use crate::geom::bilinear;
use crate::rng::Stream;

/// A plane of ink density in `0..=1`: 1 where the picture is black, 0 on bare paper. Pixel
/// `(x, y)` covers `x..x + 1` by `y..y + 1`.
#[derive(Debug, Clone)]
pub struct Density {
    plane: Plane<f32>,
}

impl Density {
    /// From tones (0 black to 1 white): `(1 − tone)^gamma`, and 0 at or above `white`, so paper
    /// stays clean. A gamma above 1 empties the light tones; below 1 it fills them.
    pub fn from_tones(tones: &Plane<f32>, gamma: f32, white: f32) -> Self {
        let gamma = gamma.max(0.01);
        let plane = tones.map(|t| {
            let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
            if t >= white {
                0.0
            } else if (gamma - 1.0).abs() < 1e-6 {
                1.0 - t
            } else {
                libm::powf(1.0 - t, gamma)
            }
        });
        Self { plane }
    }

    /// From densities as they are, clamped to `0..=1`.
    pub fn from_plane(plane: &Plane<f32>) -> Self {
        Self {
            plane: plane.map(|d| if d.is_finite() { d.clamp(0.0, 1.0) } else { 0.0 }),
        }
    }

    /// Ink densities for stippling a color picture with a set of inks on paper (all linear-light
    /// RGB). Each pixel goes to the nearest of the inks and the paper in OKLab; an ink pixel's
    /// density is the share of its area the ink must cover for the dots and the paper between them
    /// to average to the pixel's luminance. Dots of different inks never mix in one pixel, so this
    /// is a partition of the picture rather than a subtractive separation.
    pub fn inks(rgb: [&Plane<f32>; 3], inks: &[[f32; 3]], paper: [f32; 3]) -> Vec<Self> {
        let (w, h) = (rgb[0].width(), rgb[0].height());
        let lab = |c: [f32; 3]| dither_color::linear_to_oklab(c.map(|v| v.clamp(0.0, 1.0)));
        let ink_lab: Vec<[f32; 3]> = inks.iter().map(|&c| lab(c)).collect();
        let paper_lab = lab(paper);
        let paper_y = dither_color::luminance(paper);
        let ink_y: Vec<f32> = inks.iter().map(|&c| dither_color::luminance(c)).collect();
        let mut planes: Vec<Plane<f32>> = inks.iter().map(|_| Plane::new(w, h, 0.0)).collect();
        let d2 = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
        for y in 0..h {
            for x in 0..w {
                let c = [rgb[0].get(x, y), rgb[1].get(x, y), rgb[2].get(x, y)];
                let l = lab(c);
                let mut best = (d2(l, paper_lab), None);
                for (i, &k) in ink_lab.iter().enumerate() {
                    let d = d2(l, k);
                    if d < best.0 {
                        best = (d, Some(i));
                    }
                }
                let Some(i) = best.1 else { continue };
                let span = paper_y - ink_y[i];
                let cover = if span.abs() > 1e-4 {
                    (paper_y - dither_color::luminance(c)) / span
                } else {
                    1.0
                };
                planes[i].set(x, y, cover.clamp(0.0, 1.0));
            }
        }
        planes.into_iter().map(|plane| Self { plane }).collect()
    }

    pub fn plane(&self) -> &Plane<f32> {
        &self.plane
    }

    pub fn width(&self) -> u32 {
        self.plane.width()
    }

    pub fn height(&self) -> u32 {
        self.plane.height()
    }

    /// The density at a point, interpolated between pixel centers.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        bilinear(&self.plane, x, y)
    }

    /// The sum over all pixels: the ink a full-coverage print would lay down, in pixels.
    pub fn total(&self) -> f64 {
        self.plane.as_slice().iter().map(|&d| f64::from(d)).sum()
    }

    /// The same density at `factor` times the resolution, interpolated.
    pub(crate) fn upsample(&self, factor: u32) -> Self {
        if factor <= 1 {
            return self.clone();
        }
        let f = factor as f32;
        let plane = Plane::from_fn(self.width() * factor, self.height() * factor, |x, y| {
            self.at((x as f32 + 0.5) / f, (y as f32 + 0.5) / f)
        });
        Self { plane }
    }

    /// Draws positions with probability proportional to density: a pixel by its share of the total,
    /// then a uniform spot inside it.
    pub(crate) fn sampler(&self) -> Option<Sampler<'_>> {
        let mut total = 0.0f64;
        let cumulative: Vec<f64> = self
            .plane
            .as_slice()
            .iter()
            .map(|&d| {
                total += f64::from(d);
                total
            })
            .collect();
        (total > 0.0).then_some(Sampler {
            density: self,
            cumulative,
            total,
        })
    }
}

pub(crate) struct Sampler<'a> {
    density: &'a Density,
    cumulative: Vec<f64>,
    total: f64,
}

impl Sampler<'_> {
    pub(crate) fn sample(&self, stream: &mut Stream) -> [f32; 2] {
        let target = stream.unit_f64() * self.total;
        let i = self
            .cumulative
            .partition_point(|&c| c <= target)
            .min(self.cumulative.len() - 1);
        let w = self.density.width() as usize;
        let (x, y) = (i % w, i / w);
        [x as f32 + stream.unit(), y as f32 + stream.unit()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_maps_to_density_and_white_is_empty() {
        let tones = Plane::from_vec(4, 1, vec![0.0, 0.25, 0.5, 0.99]).unwrap();
        let d = Density::from_tones(&tones, 1.0, 0.98);
        assert_eq!(d.plane().as_slice(), &[1.0, 0.75, 0.5, 0.0]);
        let squared = Density::from_tones(&tones, 2.0, 1.1);
        assert!((squared.plane().get(2, 0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn inks_split_the_picture() {
        let red = [1.0, 0.0, 0.0];
        let blue = [0.0, 0.0, 1.0];
        let r = Plane::from_fn(4, 1, |x, _| [1.0, 0.6, 0.0, 1.0][x as usize]);
        let g = Plane::from_fn(4, 1, |x, _| [0.0, 0.0, 0.0, 1.0][x as usize]);
        let b = Plane::from_fn(4, 1, |x, _| [0.0, 0.0, 1.0, 1.0][x as usize]);
        let d = Density::inks([&r, &g, &b], &[red, blue], [1.0; 3]);
        assert_eq!(d.len(), 2);
        assert!((d[0].plane().get(0, 0) - 1.0).abs() < 1e-5);
        assert_eq!(d[1].plane().get(0, 0), 0.0);
        assert!(d[1].plane().get(2, 0) > 0.99);
        // Paper stays bare in every ink.
        assert!(d.iter().all(|d| d.plane().get(3, 0) == 0.0));
    }

    #[test]
    fn samples_follow_density() {
        let plane = Plane::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
        let d = Density::from_plane(&plane);
        let sampler = d.sampler().unwrap();
        let mut stream = Stream::new(3);
        for _ in 0..500 {
            let [x, y] = sampler.sample(&mut stream);
            assert!((0.0..4.0).contains(&x) && (0.0..8.0).contains(&y), "{x} {y}");
        }
        assert!(Density::from_plane(&Plane::new(3, 3, 0.0)).sampler().is_none());
    }
}
