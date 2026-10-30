//! Contour lines: marching squares (Lorensen and Cline 1987, in two dimensions) over the tone
//! plane at N levels, with the segments joined into polylines.
//!
//! The grid's vertices are pixel centers. Each crossing lies on a grid edge, found by linear
//! interpolation; segments that share an edge join, so every contour comes out as one polyline,
//! closed when it closes. Saddle cells are split by the mean of their corners. With `close`, the
//! picture is surrounded by paper, so contours that would run off the edge close along it.

use std::collections::HashMap;

use dither_base::{CancelToken, Path, PathSet, Plane};

use crate::Error;
use crate::geom::P2;

#[derive(Debug, Clone, PartialEq)]
pub struct ContourOptions {
    /// Tones to trace, `0..=1`.
    pub levels: Vec<f32>,
    /// Treat the outside as this tone, closing contours along the border. `None` leaves them open.
    pub close: Option<f32>,
    /// Put each level on its own pen layer.
    pub layer_per_level: bool,
    /// Contours shorter than this are dropped, in pixels.
    pub min_length: f32,
}

impl Default for ContourOptions {
    fn default() -> Self {
        Self {
            levels: even_levels(6),
            close: Some(1.0),
            layer_per_level: false,
            min_length: 2.0,
        }
    }
}

/// `n` levels spread evenly inside `0..1`: `(k + 1) / (n + 1)`.
pub fn even_levels(n: usize) -> Vec<f32> {
    (0..n).map(|k| (k + 1) as f32 / (n + 1) as f32).collect()
}

/// The contours of `tones` at every level.
pub fn contours(tones: &Plane<f32>, options: &ContourOptions, cancel: &CancelToken) -> Result<PathSet, Error> {
    let (w, h) = (tones.width() as usize, tones.height() as usize);
    let mut paths = Vec::new();
    // With a paper border, the grid gains a ring of vertices outside the picture.
    let pad = usize::from(options.close.is_some());
    let (gw, gh) = (w + 2 * pad, h + 2 * pad);
    let value = |x: usize, y: usize| -> f32 {
        if pad == 1 && (x == 0 || y == 0 || x == gw - 1 || y == gh - 1) {
            options.close.unwrap_or(1.0)
        } else {
            let v = tones.get((x - pad) as u32, (y - pad) as u32);
            if v.is_finite() { v } else { 1.0 }
        }
    };
    // Grid vertex (x, y) sits at pixel center (x − pad + 0.5, y − pad + 0.5).
    let position = |x: f32, y: f32| -> P2 {
        let off = 0.5 - pad as f32;
        [(x + off).clamp(0.0, w as f32), (y + off).clamp(0.0, h as f32)]
    };
    if gw < 2 || gh < 2 {
        return Ok(PathSet {
            width: w as f32,
            height: h as f32,
            ..PathSet::default()
        });
    }
    for (k, &level) in options.levels.iter().enumerate() {
        cancel.check()?;
        // Each edge is keyed by `2·(y·gw + x)` (to the right) or `+ 1` (downward).
        let mut crossing: HashMap<u64, P2> = HashMap::new();
        let mut segments: Vec<(u64, u64)> = Vec::new();
        let above = |x: usize, y: usize| value(x, y) >= level;
        let mut at = |key: u64, x0: usize, y0: usize, x1: usize, y1: usize| {
            crossing.entry(key).or_insert_with(|| {
                let (a, b) = (value(x0, y0), value(x1, y1));
                let t = if (b - a).abs() > 1e-12 {
                    ((level - a) / (b - a)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                position(
                    x0 as f32 + (x1 as f32 - x0 as f32) * t,
                    y0 as f32 + (y1 as f32 - y0 as f32) * t,
                )
            });
            key
        };
        for y in 0..gh - 1 {
            if y % 64 == 0 {
                cancel.check()?;
            }
            for x in 0..gw - 1 {
                let case = u8::from(above(x, y))
                    | u8::from(above(x + 1, y)) << 1
                    | u8::from(above(x + 1, y + 1)) << 2
                    | u8::from(above(x, y + 1)) << 3;
                if case == 0 || case == 15 {
                    continue;
                }
                let base = 2 * (y * gw + x) as u64;
                let top = at(base, x, y, x + 1, y);
                let left = at(base + 1, x, y, x, y + 1);
                let right = at(2 * (y * gw + x + 1) as u64 + 1, x + 1, y, x + 1, y + 1);
                let bottom = at(2 * ((y + 1) * gw + x) as u64, x, y + 1, x + 1, y + 1);
                let center_above =
                    (value(x, y) + value(x + 1, y) + value(x + 1, y + 1) + value(x, y + 1)) * 0.25 >= level;
                // Corners: bit 0 top-left, 1 top-right, 2 bottom-right, 3 bottom-left.
                match case {
                    1 | 14 => segments.push((left, top)),
                    2 | 13 => segments.push((top, right)),
                    3 | 12 => segments.push((left, right)),
                    4 | 11 => segments.push((right, bottom)),
                    6 | 9 => segments.push((top, bottom)),
                    7 | 8 => segments.push((left, bottom)),
                    5 => {
                        if center_above {
                            segments.push((left, bottom));
                            segments.push((top, right));
                        } else {
                            segments.push((left, top));
                            segments.push((right, bottom));
                        }
                    }
                    10 => {
                        if center_above {
                            segments.push((left, top));
                            segments.push((right, bottom));
                        } else {
                            segments.push((left, bottom));
                            segments.push((top, right));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (points, closed) in join(&segments) {
            let mut points: Vec<P2> = points.iter().map(|key| crossing[key]).collect();
            points.dedup_by(|a, b| crate::geom::dist2(*a, *b) < 1e-10);
            if closed && points.len() > 1 && crate::geom::dist2(points[0], points[points.len() - 1]) < 1e-10 {
                points.pop();
            }
            let path = Path {
                points,
                closed,
                layer: if options.layer_per_level { k as u16 } else { 0 },
                width: 0.0,
            };
            if path.points.len() >= 2 && crate::geom::path_length(&path) >= f64::from(options.min_length) {
                paths.push(path);
            }
        }
    }
    Ok(PathSet {
        width: w as f32,
        height: h as f32,
        paths,
        layers: Vec::new(),
    })
}

/// Chains segments that share edge keys into polylines; a chain that returns to its start is
/// closed. Chains are started in segment order, so the output order is fixed.
fn join(segments: &[(u64, u64)]) -> Vec<(Vec<u64>, bool)> {
    let mut by_key: HashMap<u64, [u32; 2]> = HashMap::with_capacity(segments.len() * 2);
    const NONE: u32 = u32::MAX;
    for (i, &(a, b)) in segments.iter().enumerate() {
        for key in [a, b] {
            let slot = by_key.entry(key).or_insert([NONE; 2]);
            if slot[0] == NONE {
                slot[0] = i as u32;
            } else {
                slot[1] = i as u32;
            }
        }
    }
    let mut used = vec![false; segments.len()];
    let other = |seg: u32, key: u64| {
        let (a, b) = segments[seg as usize];
        if a == key { b } else { a }
    };
    let next_seg = |key: u64, from: u32, used: &[bool]| -> Option<u32> {
        let slot = by_key.get(&key)?;
        slot.iter()
            .copied()
            .find(|&s| s != NONE && s != from && !used[s as usize])
    };
    let mut out = Vec::new();
    for start in 0..segments.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (a, b) = segments[start];
        // Forward from b.
        let mut forward = vec![a, b];
        let (mut key, mut seg) = (b, start as u32);
        while let Some(s) = next_seg(key, seg, &used) {
            used[s as usize] = true;
            key = other(s, key);
            seg = s;
            forward.push(key);
        }
        let closed = key == a && forward.len() > 2;
        if !closed {
            // Backward from a.
            let mut backward = Vec::new();
            let (mut key, mut seg) = (a, start as u32);
            while let Some(s) = next_seg(key, seg, &used) {
                used[s as usize] = true;
                key = other(s, key);
                seg = s;
                backward.push(key);
            }
            backward.reverse();
            backward.extend(forward);
            forward = backward;
        }
        out.push((forward, closed));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dark disc whose tone rises linearly with distance across its edge, so the 0.5 contour is
    /// exactly the circle of `radius`.
    fn disc(size: u32, radius: f32) -> Plane<f32> {
        let c = size as f32 * 0.5;
        Plane::from_fn(size, size, |x, y| {
            let d = (x as f32 + 0.5 - c).hypot(y as f32 + 0.5 - c);
            ((d - radius) / 4.0 + 0.5).clamp(0.0, 1.0)
        })
    }

    #[test]
    fn a_disc_gives_one_closed_contour_of_its_circumference() {
        let tones = disc(80, 25.0);
        let options = ContourOptions {
            levels: vec![0.5],
            ..ContourOptions::default()
        };
        let set = contours(&tones, &options, &CancelToken::never()).unwrap();
        assert_eq!(set.paths.len(), 1);
        let path = &set.paths[0];
        assert!(path.closed);
        let length = crate::geom::path_length(path);
        let want = std::f64::consts::TAU * 25.0;
        assert!((length - want).abs() / want < 0.005, "{length} vs {want}");
        for p in &path.points {
            let r = (p[0] - 40.0).hypot(p[1] - 40.0);
            assert!((r - 25.0).abs() < 0.1, "{r}");
        }
    }

    #[test]
    fn contours_close_at_the_border_only_when_asked() {
        let tones = Plane::from_fn(40, 20, |x, _| x as f32 / 40.0);
        let open = ContourOptions {
            levels: vec![0.5],
            close: None,
            ..ContourOptions::default()
        };
        let set = contours(&tones, &open, &CancelToken::never()).unwrap();
        assert_eq!(set.paths.len(), 1);
        assert!(!set.paths[0].closed);
        let closed = contours(
            &tones,
            &ContourOptions {
                levels: vec![0.5],
                ..ContourOptions::default()
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(closed.paths.len(), 1);
        assert!(closed.paths[0].closed);
    }

    #[test]
    fn levels_spread_evenly() {
        assert_eq!(even_levels(3), vec![0.25, 0.5, 0.75]);
    }
}
