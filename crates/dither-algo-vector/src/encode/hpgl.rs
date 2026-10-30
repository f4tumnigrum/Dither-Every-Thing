//! HP-GL for pen plotters: `IN`, a pen select per layer, then `PU`/`PD` moves in plotter units
//! (40 per mm by default). HP-GL's y axis points up, so y is flipped against the page by default.

use std::fmt::Write;

use dither_base::PathSet;

use super::{by_layer, stroke_points};
use crate::Placement;

#[derive(Debug, Clone, PartialEq)]
pub struct HpglOptions {
    pub placement: Placement,
    /// Plotter units per mm: 40 for HP plotters (0.025 mm per unit).
    pub units_per_mm: f64,
    /// Select pen `layer + 1` for each layer; false draws everything with pen 1.
    pub pens: bool,
    /// Pen speed in cm/s, if the plotter should be told.
    pub velocity: Option<f64>,
    /// Put the origin at the bottom-left with y up, as plotters expect.
    pub flip_y: bool,
}

impl HpglOptions {
    pub fn new(placement: Placement) -> Self {
        Self {
            placement,
            units_per_mm: 40.0,
            pens: true,
            velocity: None,
            flip_y: true,
        }
    }
}

/// Paths as HP-GL, a pen at a time.
pub fn hpgl(set: &PathSet, options: &HpglOptions) -> Vec<u8> {
    let place = &options.placement;
    let height = place.page[1];
    let unit = |p: [f32; 2]| {
        let [x, y] = place.map(p);
        let y = if options.flip_y { height - y } else { y };
        (
            (x * options.units_per_mm).round() as i64,
            (y * options.units_per_mm).round() as i64,
        )
    };
    let mut s = String::from("IN;\n");
    if let Some(v) = options.velocity {
        let _ = writeln!(s, "VS{};", super::num(v, 1));
    }
    let mut current_pen = 0;
    for (layer, paths) in by_layer(set) {
        let pen = if options.pens { u32::from(layer) + 1 } else { 1 };
        if pen != current_pen {
            let _ = writeln!(s, "SP{pen};");
            current_pen = pen;
        }
        for path in paths {
            let mut points = stroke_points(path).map(unit);
            let Some((x, y)) = points.next() else { continue };
            let _ = writeln!(s, "PU{x},{y};");
            let rest: Vec<String> = points.map(|(x, y)| format!("{x},{y}")).collect();
            if rest.is_empty() {
                s.push_str("PD;\n");
            } else {
                let _ = writeln!(s, "PD{};", rest.join(","));
            }
        }
        s.push_str("PU;\n");
    }
    s.push_str("SP0;\n");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::Path;

    #[test]
    fn hpgl_moves_in_plotter_units() {
        let set = PathSet {
            width: 100.0,
            height: 100.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
                    closed: true,
                    ..Path::default()
                },
                Path {
                    points: vec![[50.0, 50.0]],
                    layer: 2,
                    ..Path::default()
                },
            ],
            layers: Vec::new(),
        };
        let text = String::from_utf8(hpgl(&set, &HpglOptions::new(Placement::scale(1.0, 100.0, 100.0)))).unwrap();
        assert!(
            text.starts_with("IN;\nSP1;\nPU0,4000;\nPD400,4000,400,3600,0,4000;\n"),
            "{text}"
        );
        assert!(text.contains("SP3;\nPU2000,2000;\nPD;\n"));
        assert!(text.ends_with("SP0;\n"));
        // Every instruction is two letters, numbers and a semicolon.
        for line in text.lines() {
            let (code, args) = line.split_at(2);
            assert!(code.chars().all(|c| c.is_ascii_uppercase()), "{line}");
            let args = args.strip_suffix(';').expect("terminated");
            assert!(
                args.split(',').all(|a| a.is_empty() || a.parse::<i64>().is_ok()),
                "{line}"
            );
        }
    }
}
