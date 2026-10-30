//! Single-line patterns: a spiral or rows of waves whose wiggle carries the picture.
//!
//! The line follows a carrier (an Archimedean spiral, or horizontal rows) and oscillates across it
//! with a sine whose amplitude and frequency rise with darkness. The phase accumulates along the
//! carrier's arc length, so a changing frequency never makes the line jump.

use dither_base::{CancelToken, Path, PathSet, Plane};

use crate::Error;
use crate::geom::{P2, bilinear};

#[derive(Debug, Clone, PartialEq)]
pub struct SpiralOptions {
    /// The spiral's center as a fraction of the picture size.
    pub center: [f32; 2],
    /// Distance between turns, in pixels.
    pub spacing: f32,
    /// The widest oscillation as a fraction of half the spacing.
    pub amplitude: f32,
    /// Oscillations per pixel of arc in the lightest and darkest inked tones.
    pub frequency: (f32, f32),
    /// Shape of the darkness response: `(1 − tone)^gamma`.
    pub gamma: f32,
    /// Sampling step along the carrier, in pixels; at most a quarter period is used.
    pub step: f32,
    /// Keep the spiral inside the picture's inscribed circle rather than its corners.
    pub inscribed: bool,
}

impl Default for SpiralOptions {
    fn default() -> Self {
        Self {
            center: [0.5, 0.5],
            spacing: 4.0,
            amplitude: 0.9,
            frequency: (0.05, 0.6),
            gamma: 1.0,
            step: 0.5,
            inscribed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaveOptions {
    /// Distance between rows, in pixels.
    pub spacing: f32,
    pub amplitude: f32,
    pub frequency: (f32, f32),
    pub gamma: f32,
    pub step: f32,
    /// Join the rows end to end into one line, turning at the edges.
    pub single_line: bool,
}

impl Default for WaveOptions {
    fn default() -> Self {
        Self {
            spacing: 5.0,
            amplitude: 0.9,
            frequency: (0.05, 0.5),
            gamma: 1.0,
            step: 0.5,
            single_line: true,
        }
    }
}

fn darkness(tones: &Plane<f32>, p: P2, gamma: f32) -> f32 {
    let d = 1.0 - bilinear(tones, p[0], p[1]).clamp(0.0, 1.0);
    if (gamma - 1.0).abs() < 1e-6 {
        d
    } else {
        libm::powf(d, gamma.max(0.01))
    }
}

/// One oscillating stroke along a carrier: at each step, the carrier point, its unit normal and
/// the arc length to the next point come from `carrier`.
struct Oscillator {
    phase: f32,
}

impl Oscillator {
    /// The point `amplitude` across the carrier at the current phase, then advances by `ds`.
    fn point(&mut self, at: P2, normal: P2, d: f32, half: f32, opts: (f32, (f32, f32)), ds: f32) -> P2 {
        let (amplitude, (f0, f1)) = opts;
        let a = amplitude * half * d;
        let offset = a * libm::sinf(self.phase);
        let freq = if d > 0.0 { f0 + (f1 - f0) * d } else { 0.0 };
        self.phase += std::f32::consts::TAU * freq * ds;
        if self.phase > std::f32::consts::TAU {
            self.phase -= std::f32::consts::TAU;
        }
        [at[0] + normal[0] * offset, at[1] + normal[1] * offset]
    }
}

/// A step small enough to resolve a quarter of the fastest oscillation.
fn fine_step(step: f32, f_max: f32) -> f32 {
    step.max(0.05).min(0.25 / f_max.max(1e-3))
}

/// A single spiral line over `tones` (0 black to 1 white).
pub fn spiral(tones: &Plane<f32>, options: &SpiralOptions, cancel: &CancelToken) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as f32, tones.height() as f32);
    let c = [options.center[0] * w, options.center[1] * h];
    let reach = if options.inscribed {
        c[0].min(w - c[0]).min(c[1]).min(h - c[1])
    } else {
        [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
            .iter()
            .map(|q: &P2| (q[0] - c[0]).hypot(q[1] - c[1]))
            .fold(0.0f32, f32::max)
    };
    let spacing = options.spacing.max(0.25);
    let b = spacing / std::f32::consts::TAU;
    let step = fine_step(options.step, options.frequency.0.max(options.frequency.1));
    let mut osc = Oscillator { phase: 0.0 };
    let mut points = Vec::new();
    let mut theta = 0.0f32;
    let mut n = 0u32;
    loop {
        n += 1;
        if n.is_multiple_of(65536) {
            cancel.check()?;
        }
        let r = b * theta;
        if r > reach {
            break;
        }
        let (s, co) = (libm::sinf(theta), libm::cosf(theta));
        let at = [c[0] + r * co, c[1] + r * s];
        // The outward normal of r = bθ is close to the radius once a turn is done; near the
        // center the radial direction keeps the wiggle across the turns.
        let normal = [co, s];
        // Arc length per radian is √(r² + b²).
        let per_radian = (r * r + b * b).sqrt();
        let dtheta = step / per_radian;
        let inside = (0.0..w).contains(&at[0]) && (0.0..h).contains(&at[1]);
        let d = if inside {
            darkness(tones, at, options.gamma)
        } else {
            0.0
        };
        let p = osc.point(
            at,
            normal,
            d,
            spacing * 0.5,
            (options.amplitude, options.frequency),
            step,
        );
        points.push([p[0].clamp(0.0, w), p[1].clamp(0.0, h)]);
        theta += dtheta;
    }
    Ok(PathSet {
        width: w,
        height: h,
        paths: vec![Path {
            points: crate::optimize::drop_collinear(&points, 0.02),
            closed: false,
            layer: 0,
            width: 0.0,
        }],
        layers: Vec::new(),
    })
}

/// Rows of waves over `tones`; one line when `single_line`.
pub fn waves(tones: &Plane<f32>, options: &WaveOptions, cancel: &CancelToken) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as f32, tones.height() as f32);
    let spacing = options.spacing.max(0.25);
    let step = fine_step(options.step, options.frequency.0.max(options.frequency.1));
    let rows = (h / spacing).floor().max(1.0) as u32;
    let top = (h - (rows - 1) as f32 * spacing) * 0.5;
    let count = (w / step).ceil().max(1.0) as u32;
    let mut paths: Vec<Path> = Vec::new();
    let mut line: Vec<P2> = Vec::new();
    let mut osc = Oscillator { phase: 0.0 };
    for row in 0..rows {
        cancel.check()?;
        let y = top + row as f32 * spacing;
        let reverse = options.single_line && row % 2 == 1;
        let mut points = Vec::with_capacity(count as usize + 1);
        if !options.single_line {
            osc.phase = 0.0;
        }
        for i in 0..=count {
            let x = w * i as f32 / count as f32;
            let x = if reverse { w - x } else { x };
            let at = [x, y];
            let d = darkness(tones, at, options.gamma);
            let p = osc.point(
                at,
                [0.0, 1.0],
                d,
                spacing * 0.5,
                (options.amplitude, options.frequency),
                w / count as f32,
            );
            points.push([p[0], p[1].clamp(0.0, h)]);
        }
        let points = crate::optimize::drop_collinear(&points, 0.02);
        if options.single_line {
            line.extend(points);
        } else {
            paths.push(Path {
                points,
                closed: false,
                layer: 0,
                width: 0.0,
            });
        }
    }
    if options.single_line {
        paths.push(Path {
            points: line,
            closed: false,
            layer: 0,
            width: 0.0,
        });
    }
    Ok(PathSet {
        width: w,
        height: h,
        paths,
        layers: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spiral_is_one_line_that_wiggles_more_in_the_dark() {
        let tones = Plane::from_fn(100, 100, |x, _| if x < 50 { 0.0 } else { 1.0 });
        let set = spiral(&tones, &SpiralOptions::default(), &CancelToken::never()).unwrap();
        assert_eq!(set.paths.len(), 1);
        let points = &set.paths[0].points;
        let length_where = |dark: bool| -> f32 {
            points
                .windows(2)
                .filter(|s| (s[0][0] < 45.0) == dark && (s[0][0] < 45.0 || s[0][0] > 55.0))
                .map(|s| crate::geom::dist(s[0], s[1]))
                .sum()
        };
        // The same carrier length on both halves, but the dark side's wiggles make it far longer.
        assert!(length_where(true) > 1.8 * length_where(false));
    }

    #[test]
    fn waves_join_rows_into_one_line() {
        let tones = Plane::from_fn(60, 40, |x, _| x as f32 / 60.0);
        let one = waves(&tones, &WaveOptions::default(), &CancelToken::never()).unwrap();
        assert_eq!(one.paths.len(), 1);
        let rows = waves(
            &tones,
            &WaveOptions {
                single_line: false,
                ..WaveOptions::default()
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(rows.paths.len(), 8);
        // Each row stays within its band.
        for (i, p) in rows.paths.iter().enumerate() {
            let y = 2.5 + 5.0 * i as f32;
            assert!(p.points.iter().all(|q| (q[1] - y).abs() <= 2.5 + 1e-3));
        }
    }
}
