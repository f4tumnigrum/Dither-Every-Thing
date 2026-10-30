//! Hatching and engraving: straight parallel lines over the picture.
//!
//! - [`cross_hatch`]: layers of lines at different angles; layer k is drawn where the tone is below
//!   its threshold t_k, so darker tones collect more layers, as in pen-and-ink drawing.
//! - [`engrave`]: one set of lines whose width follows the density, as in copperplate engraving.
//!   The width is quantized into levels so each run of a level is one path with one width; for
//!   pens of a fixed width, each run can instead be filled with parallel passes.

use dither_base::{CancelToken, Path, PathSet, Plane};

use crate::Error;
use crate::geom::{P2, bilinear};

/// One layer of cross-hatching.
#[derive(Debug, Clone, PartialEq)]
pub struct HatchLayer {
    /// Line direction in degrees, counterclockwise from +x with y down on screen.
    pub angle: f32,
    /// Distance between lines, in pixels.
    pub spacing: f32,
    /// Lines appear where the tone is below this.
    pub below: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HatchOptions {
    pub layers: Vec<HatchLayer>,
    /// Sampling step along lines, in pixels.
    pub step: f32,
    /// Runs shorter than this are dropped, in pixels.
    pub min_length: f32,
    /// Draw alternate lines in opposite directions, so a plotter sweeps back and forth.
    pub serpentine: bool,
    /// Put each hatch layer on its own pen layer.
    pub layer_per_hatch: bool,
}

impl HatchOptions {
    /// `count` layers at angles `angle + k·angle_step`, thresholds spread evenly below `top`.
    pub fn even(count: usize, angle: f32, angle_step: f32, spacing: f32, top: f32) -> Self {
        let count = count.max(1);
        let layers = (0..count)
            .map(|k| HatchLayer {
                angle: angle + k as f32 * angle_step,
                spacing,
                below: top * (count - k) as f32 / count as f32,
            })
            .collect();
        Self {
            layers,
            ..Self::default()
        }
    }
}

impl Default for HatchOptions {
    fn default() -> Self {
        Self {
            layers: vec![
                HatchLayer {
                    angle: 45.0,
                    spacing: 6.0,
                    below: 0.8,
                },
                HatchLayer {
                    angle: -45.0,
                    spacing: 6.0,
                    below: 0.55,
                },
                HatchLayer {
                    angle: 0.0,
                    spacing: 6.0,
                    below: 0.3,
                },
                HatchLayer {
                    angle: 90.0,
                    spacing: 6.0,
                    below: 0.12,
                },
            ],
            step: 1.0,
            min_length: 2.0,
            serpentine: true,
            layer_per_hatch: false,
        }
    }
}

/// The lines of one direction over a `width × height` rectangle: for each line, its clipped start
/// and end, with lines `spacing` apart and one through the rectangle's center.
pub(crate) fn line_family(width: f32, height: f32, angle_deg: f32, spacing: f32) -> Vec<(P2, P2)> {
    let a = angle_deg.to_radians();
    let (dx, dy) = (libm::cosf(a), libm::sinf(a));
    let (nx, ny) = (-dy, dx);
    let center = [width * 0.5, height * 0.5];
    let corners = [[0.0, 0.0], [width, 0.0], [0.0, height], [width, height]];
    let reach = corners
        .iter()
        .map(|c| ((c[0] - center[0]) * nx + (c[1] - center[1]) * ny).abs())
        .fold(0.0f32, f32::max);
    let spacing = spacing.max(0.05);
    let n = (reach / spacing).floor() as i32;
    let half = (width * width + height * height).sqrt();
    let mut out = Vec::new();
    for k in -n..=n {
        let o = k as f32 * spacing;
        let base = [center[0] + o * nx, center[1] + o * ny];
        let a = [base[0] - half * dx, base[1] - half * dy];
        let b = [base[0] + half * dx, base[1] + half * dy];
        if let Some(seg) = clip(a, b, width, height) {
            out.push(seg);
        }
    }
    out
}

/// Liang–Barsky clipping of `a..b` to `0..w × 0..h`.
fn clip(a: P2, b: P2, w: f32, h: f32) -> Option<(P2, P2)> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, a[0]), (dx, w - a[0]), (-dy, a[1]), (dy, h - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 < t1).then(|| ([a[0] + t0 * dx, a[1] + t0 * dy], [a[0] + t1 * dx, a[1] + t1 * dy]))
}

/// The runs along `a..b` where `value(point) > 0`, with ends found by linear interpolation between
/// samples `step` apart.
fn runs(a: P2, b: P2, step: f32, value: &dyn Fn(P2) -> f32, out: &mut Vec<(P2, P2)>) {
    let len = crate::geom::dist(a, b);
    if len <= 0.0 {
        return;
    }
    let n = (len / step.max(0.05)).ceil().max(1.0) as u32;
    let at = |i: u32| {
        let t = i as f32 / n as f32;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    };
    let mut start: Option<P2> = None;
    let mut prev = (at(0), value(at(0)));
    if prev.1 > 0.0 {
        start = Some(prev.0);
    }
    for i in 1..=n {
        let p = at(i);
        let v = value(p);
        let crossing = || {
            let t = prev.1 / (prev.1 - v);
            [prev.0[0] + (p[0] - prev.0[0]) * t, prev.0[1] + (p[1] - prev.0[1]) * t]
        };
        match (start, v > 0.0) {
            (None, true) => start = Some(if prev.1 < 0.0 { crossing() } else { prev.0 }),
            (Some(s), false) => {
                out.push((s, if v < 0.0 { crossing() } else { p }));
                start = None;
            }
            _ => {}
        }
        prev = (p, v);
    }
    if let Some(s) = start {
        out.push((s, b));
    }
}

/// Cross-hatching over `tones` (0 black to 1 white).
pub fn cross_hatch(tones: &Plane<f32>, options: &HatchOptions, cancel: &CancelToken) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as f32, tones.height() as f32);
    let mut paths = Vec::new();
    let mut found = Vec::new();
    for (k, layer) in options.layers.iter().enumerate() {
        cancel.check()?;
        let below = layer.below;
        let value = |p: P2| below - bilinear(tones, p[0], p[1]);
        for (n, (a, b)) in line_family(w, h, layer.angle, layer.spacing).into_iter().enumerate() {
            found.clear();
            runs(a, b, options.step, &value, &mut found);
            let flip = options.serpentine && n % 2 == 1;
            if flip {
                found.reverse();
            }
            for &(s, e) in &found {
                if crate::geom::dist(s, e) < options.min_length {
                    continue;
                }
                let points = if flip { vec![e, s] } else { vec![s, e] };
                paths.push(Path {
                    points,
                    closed: false,
                    layer: if options.layer_per_hatch { k as u16 } else { 0 },
                    width: 0.0,
                });
            }
        }
    }
    Ok(PathSet {
        width: w,
        height: h,
        paths,
        layers: Vec::new(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngraveOptions {
    pub angle: f32,
    /// Distance between line centers, in pixels.
    pub spacing: f32,
    /// Line width at full density; at most `spacing`.
    pub max_width: f32,
    /// Line width just above paper; lighter than `white` draws nothing.
    pub min_width: f32,
    /// Tones at or above this leave paper.
    pub white: f32,
    /// Width levels: each run of one level becomes one path.
    pub levels: u32,
    pub step: f32,
    /// When set, the pen width: runs are filled with parallel strokes of this width instead of
    /// one stroke of the run's width.
    pub passes: Option<f32>,
    pub serpentine: bool,
}

impl Default for EngraveOptions {
    fn default() -> Self {
        Self {
            angle: 0.0,
            spacing: 5.0,
            max_width: 4.5,
            min_width: 0.3,
            white: 0.97,
            levels: 8,
            step: 1.0,
            passes: None,
            serpentine: true,
        }
    }
}

/// Engraving: parallel lines whose width tracks `density`-like darkness of `tones`.
pub fn engrave(tones: &Plane<f32>, options: &EngraveOptions, cancel: &CancelToken) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as f32, tones.height() as f32);
    let levels = options.levels.max(1);
    let max_width = options.max_width.min(options.spacing).max(0.01);
    let min_width = options.min_width.clamp(0.0, max_width);
    let width_of = |level: u32| min_width + (max_width - min_width) * level as f32 / levels as f32;
    // The level of a tone: 0 for paper, 1..=levels for ink.
    let level_at = |p: P2| {
        let t = bilinear(tones, p[0], p[1]).clamp(0.0, 1.0);
        if t >= options.white {
            0
        } else {
            let d = 1.0 - t / options.white.max(1e-3);
            ((d * levels as f32).ceil() as u32).clamp(1, levels)
        }
    };
    let a = options.angle.to_radians();
    let normal = [-libm::sinf(a), libm::cosf(a)];
    let mut paths = Vec::new();
    for (n, (a, b)) in line_family(w, h, options.angle, options.spacing)
        .into_iter()
        .enumerate()
    {
        if n % 32 == 0 {
            cancel.check()?;
        }
        let len = crate::geom::dist(a, b);
        let count = (len / options.step.max(0.05)).ceil().max(1.0) as u32;
        let at = |i: u32| {
            let t = i as f32 / count as f32;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let mut line = Vec::new();
        let mut run: Option<(P2, u32)> = None;
        for i in 0..=count {
            let p = at(i);
            let level = level_at(p);
            match run {
                Some((s, l)) if l == level => {
                    if i == count {
                        line.push((s, p, l));
                    }
                }
                Some((s, l)) => {
                    line.push((s, p, l));
                    run = (level > 0).then_some((p, level));
                }
                None if level > 0 => run = Some((p, level)),
                None => {}
            }
        }
        let flip = options.serpentine && n % 2 == 1;
        if flip {
            line.reverse();
        }
        for (s, e, level) in line {
            let (s, e) = if flip { (e, s) } else { (s, e) };
            let width = width_of(level);
            match options.passes {
                None => paths.push(Path {
                    points: vec![s, e],
                    closed: false,
                    layer: 0,
                    width,
                }),
                Some(pen) => {
                    let pen = pen.max(0.01);
                    let strokes = (width / pen).ceil().max(1.0) as u32;
                    let reach = (width - pen).max(0.0) * 0.5;
                    for k in 0..strokes {
                        let o = if strokes == 1 {
                            0.0
                        } else {
                            -reach + 2.0 * reach * k as f32 / (strokes - 1) as f32
                        };
                        let off = [normal[0] * o, normal[1] * o];
                        let (ps, pe) = ([s[0] + off[0], s[1] + off[1]], [e[0] + off[0], e[1] + off[1]]);
                        let points = if k % 2 == 0 { vec![ps, pe] } else { vec![pe, ps] };
                        paths.push(Path {
                            points,
                            closed: false,
                            layer: 0,
                            width: pen,
                        });
                    }
                }
            }
        }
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

    fn ramp(w: u32, h: u32) -> Plane<f32> {
        Plane::from_fn(w, h, |x, _| (x as f32 + 0.5) / w as f32)
    }

    #[test]
    fn layers_appear_below_their_tones() {
        let tones = ramp(200, 100);
        let options = HatchOptions {
            layer_per_hatch: true,
            ..HatchOptions::default()
        };
        let set = cross_hatch(&tones, &options, &CancelToken::never()).unwrap();
        for (k, layer) in options.layers.iter().enumerate() {
            let paths: Vec<_> = set.paths.iter().filter(|p| p.layer == k as u16).collect();
            assert!(!paths.is_empty(), "layer {k}");
            // Every point lies where the tone is below the layer's threshold (to within a step).
            let edge = layer.below * 200.0 + 1.5;
            assert!(paths.iter().flat_map(|p| &p.points).all(|q| q[0] <= edge), "layer {k}");
        }
        // Darker tones are covered by more line length.
        let length_in = |x0: f32, x1: f32| -> f32 {
            set.paths
                .iter()
                .filter(|p| p.points.iter().all(|q| (x0..x1).contains(&q[0])))
                .map(|p| crate::geom::dist(p.points[0], p.points[1]))
                .sum()
        };
        assert!(length_in(0.0, 20.0) > 0.0);
        let dark = set.paths.iter().filter(|p| p.points[0][0] < 20.0).count();
        let light = set.paths.iter().filter(|p| p.points[0][0] > 120.0).count();
        assert!(dark > light, "{dark} {light}");
    }

    #[test]
    fn clip_keeps_segments_inside() {
        let lines = line_family(30.0, 20.0, 30.0, 2.0);
        assert!(lines.len() > 10);
        for (a, b) in lines {
            for p in [a, b] {
                assert!(
                    (-1e-3..=30.001).contains(&p[0]) && (-1e-3..=20.001).contains(&p[1]),
                    "{p:?}"
                );
            }
        }
    }

    #[test]
    fn engraving_widths_follow_darkness() {
        let tones = ramp(120, 40);
        let set = engrave(&tones, &EngraveOptions::default(), &CancelToken::never()).unwrap();
        let mean_width = |x0: f32, x1: f32| {
            let ws: Vec<f32> = set
                .paths
                .iter()
                .filter(|p| {
                    let mid = (p.points[0][0] + p.points[1][0]) * 0.5;
                    (x0..x1).contains(&mid)
                })
                .map(|p| p.width)
                .collect();
            ws.iter().sum::<f32>() / ws.len().max(1) as f32
        };
        assert!(mean_width(0.0, 30.0) > mean_width(60.0, 110.0) + 1.0);
        assert!(set.paths.iter().all(|p| p.width <= 4.5 + 1e-6));
        let passes = engrave(
            &tones,
            &EngraveOptions {
                passes: Some(0.5),
                ..EngraveOptions::default()
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert!(passes.paths.len() > set.paths.len());
        assert!(passes.paths.iter().all(|p| (p.width - 0.5).abs() < 1e-6));
    }
}
