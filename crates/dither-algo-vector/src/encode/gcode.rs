//! G-code in the GRBL dialect: vector paths for lasers, pen plotters with a Z axis or a servo, and
//! raster laser engraving with per-scanline power modulation.
//!
//! Lasers use GRBL's laser mode: `M4` (dynamic power, scaled with speed) or `M3` (constant), `S`
//! from 0 to the machine's `$30` maximum, and `G0` moves with the beam off. Numbers are plain
//! decimals, never exponents, as GRBL requires.

use std::fmt::Write;

use dither_base::{PathSet, Plane};

use super::{by_layer, num, stroke_points};
use crate::Placement;

/// The machine's units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcodeUnits {
    /// `G21`.
    Millimeters,
    /// `G20`.
    Inches,
}

impl GcodeUnits {
    fn per_mm(self) -> f64 {
        match self {
            Self::Millimeters => 1.0,
            Self::Inches => 1.0 / 25.4,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Millimeters => "G21",
            Self::Inches => "G20",
        }
    }
}

/// What draws.
#[derive(Debug, Clone, PartialEq)]
pub enum Tool {
    /// A laser at `power` (`0..=1` of `s_max`); `dynamic` uses `M4`, which GRBL scales with the
    /// actual speed so corners do not burn.
    Laser { power: f32, dynamic: bool },
    /// A pen on the Z axis: up and down heights in machine units, plunge feed per minute.
    Pen { up: f64, down: f64, plunge_feed: f64 },
    /// A pen lifted by a servo on the spindle output: `M3 S<down>` lowers, `M3 S<up>` lifts, with
    /// a dwell after each.
    Servo { up: u32, down: u32, dwell_ms: u32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GcodeOptions {
    pub placement: Placement,
    pub units: GcodeUnits,
    /// Drawing feed, machine units per minute.
    pub feed: f64,
    /// Travel feed for `G1` travel; `None` travels with `G0` rapids.
    pub travel_feed: Option<f64>,
    pub tool: Tool,
    /// The machine's `$30`: the `S` of full power.
    pub s_max: u32,
    /// Put the origin at the bottom-left with y up.
    pub flip_y: bool,
    pub precision: usize,
    /// Pause with `M0` before each layer after the first, to change pens.
    pub pause_between_layers: bool,
}

impl GcodeOptions {
    pub fn new(placement: Placement, tool: Tool) -> Self {
        Self {
            placement,
            units: GcodeUnits::Millimeters,
            feed: 1500.0,
            travel_feed: None,
            tool,
            s_max: 1000,
            flip_y: true,
            precision: 3,
            pause_between_layers: false,
        }
    }
}

struct Writer {
    s: String,
    precision: usize,
}

impl Writer {
    fn line(&mut self, text: &str) {
        self.s.push_str(text);
        self.s.push('\n');
    }

    fn n(&self, v: f64) -> String {
        num(v, self.precision)
    }
}

/// Vector G-code for paths, a layer at a time.
pub fn gcode(set: &PathSet, options: &GcodeOptions) -> Vec<u8> {
    let place = &options.placement;
    let k = options.units.per_mm();
    let height = place.page[1];
    let mut w = Writer {
        s: String::new(),
        precision: options.precision,
    };
    let at = |p: [f32; 2]| {
        let [x, y] = place.map(p);
        let y = if options.flip_y { height - y } else { y };
        [x * k, y * k]
    };
    w.line("; dither-every-thing vector G-code (GRBL)");
    w.line(&format!("{} G90 G17 G94", options.units.code()));
    let s_of = |power: f32| (f64::from(power.clamp(0.0, 1.0)) * f64::from(options.s_max)).round() as u32;
    match &options.tool {
        Tool::Laser { dynamic, .. } => w.line(&format!("{} S0", if *dynamic { "M4" } else { "M3" })),
        Tool::Pen { up, .. } => {
            let line = format!("G0 Z{}", w.n(*up));
            w.line(&line);
        }
        Tool::Servo { up, dwell_ms, .. } => {
            w.line(&format!("M3 S{up}"));
            w.line(&format!("G4 P{}", w.n(f64::from(*dwell_ms) / 1000.0)));
        }
    }
    let travel = |w: &mut Writer, [x, y]: [f64; 2]| {
        let line = match options.travel_feed {
            None => format!("G0 X{} Y{}", w.n(x), w.n(y)),
            Some(f) => format!("G1 X{} Y{} F{}", w.n(x), w.n(y), w.n(f)),
        };
        w.line(&line);
    };
    let pen_down = |w: &mut Writer| match &options.tool {
        Tool::Laser { .. } => {}
        Tool::Pen { down, plunge_feed, .. } => {
            let line = format!("G1 Z{} F{}", w.n(*down), w.n(*plunge_feed));
            w.line(&line);
        }
        Tool::Servo { down, dwell_ms, .. } => {
            w.line(&format!("M3 S{down}"));
            let line = format!("G4 P{}", w.n(f64::from(*dwell_ms) / 1000.0));
            w.line(&line);
        }
    };
    let pen_up = |w: &mut Writer| match &options.tool {
        Tool::Laser { .. } => {}
        Tool::Pen { up, .. } => {
            let line = format!("G0 Z{}", w.n(*up));
            w.line(&line);
        }
        Tool::Servo { up, dwell_ms, .. } => {
            w.line(&format!("M3 S{up}"));
            let line = format!("G4 P{}", w.n(f64::from(*dwell_ms) / 1000.0));
            w.line(&line);
        }
    };
    for (n, (layer, paths)) in by_layer(set).into_iter().enumerate() {
        let name = super::pen(&set.layers, layer)
            .name
            .replace(['(', ')', ';', '\n', '\r'], " ");
        w.line(&format!("; layer {}: {name}", u32::from(layer) + 1));
        if n > 0 && options.pause_between_layers {
            w.line("M0");
        }
        for path in paths {
            let mut points = stroke_points(path).map(at);
            let Some(start) = points.next() else { continue };
            travel(&mut w, start);
            pen_down(&mut w);
            let mut first = true;
            let mut any = false;
            let power = match &options.tool {
                Tool::Laser { power, .. } => Some(s_of(*power)),
                _ => None,
            };
            let draw = |w: &mut Writer, [x, y]: [f64; 2], first: bool| {
                let mut line = format!("G1 X{} Y{}", w.n(x), w.n(y));
                if first {
                    if let Some(s) = power {
                        let _ = write!(line, " S{s}");
                    }
                    let _ = write!(line, " F{}", w.n(options.feed));
                }
                w.line(&line);
            };
            for p in points {
                draw(&mut w, p, first);
                first = false;
                any = true;
            }
            if !any {
                // A dot: touch the spot.
                draw(&mut w, start, true);
            }
            if power.is_some() {
                w.line("S0");
            }
            pen_up(&mut w);
        }
    }
    match &options.tool {
        Tool::Laser { .. } => w.line("M5"),
        Tool::Servo { .. } | Tool::Pen { .. } => {}
    }
    w.line("G0 X0 Y0");
    w.line("M2");
    w.s.into_bytes()
}

#[derive(Debug, Clone, PartialEq)]
pub struct RasterGcodeOptions {
    /// Size of a pixel in mm (25.4 / DPI); also the scanline pitch.
    pub pixel_mm: f64,
    /// Where pixel (0, 0)'s corner sits, in mm.
    pub origin: [f64; 2],
    pub units: GcodeUnits,
    /// Engraving feed, machine units per minute.
    pub feed: f64,
    /// Power at the lightest inked pixel and at full ink, `0..=1` of `s_max`.
    pub power: (f32, f32),
    pub s_max: u32,
    /// Pixels with less ink than this are skipped.
    pub threshold: f32,
    /// Engrave alternate lines right to left.
    pub bidirectional: bool,
    /// Run-up beyond each line's ends, in mm, so the head is at speed while firing.
    pub overscan: f64,
    /// `M4` dynamic power.
    pub dynamic: bool,
    /// Put the origin at the bottom-left with y up.
    pub flip_y: bool,
    pub precision: usize,
}

impl Default for RasterGcodeOptions {
    fn default() -> Self {
        Self {
            pixel_mm: 0.1,
            origin: [0.0, 0.0],
            units: GcodeUnits::Millimeters,
            feed: 3000.0,
            power: (0.05, 1.0),
            s_max: 1000,
            threshold: 0.01,
            bidirectional: true,
            overscan: 2.0,
            dynamic: true,
            flip_y: true,
            precision: 3,
        }
    }
}

/// Raster laser engraving of `ink` (`0..=1`, 1 burns at full power): one pass per row, the power
/// changing along the row with the ink, consecutive pixels of one power merged into one move.
/// Blank rows are skipped; each row runs only between its first and last inked pixel.
pub fn gcode_raster(ink: &Plane<f32>, options: &RasterGcodeOptions) -> Vec<u8> {
    let k = options.units.per_mm();
    let mut w = Writer {
        s: String::new(),
        precision: options.precision,
    };
    let (width, height) = (ink.width(), ink.height());
    let total_h = f64::from(height) * options.pixel_mm;
    let s_of = |v: f32| -> u32 {
        if v < options.threshold || !v.is_finite() {
            return 0;
        }
        let (lo, hi) = options.power;
        let p = lo + (hi - lo) * v.clamp(0.0, 1.0);
        (f64::from(p.clamp(0.0, 1.0)) * f64::from(options.s_max)).round() as u32
    };
    w.line("; dither-every-thing raster G-code (GRBL laser mode)");
    w.line(&format!("{} G90 G17 G94", options.units.code()));
    w.line(&format!("{} S0", if options.dynamic { "M4" } else { "M3" }));
    let line_feed = format!(" F{}", w.n(options.feed));
    let mut forward = true;
    for y in 0..height {
        let row = ink.row(y);
        let powers: Vec<u32> = row.iter().map(|&v| s_of(v)).collect();
        let Some(first) = powers.iter().position(|&s| s > 0) else {
            continue;
        };
        let last = powers.iter().rposition(|&s| s > 0).expect("one inked pixel");
        let cy = (f64::from(y) + 0.5) * options.pixel_mm;
        let my = if options.flip_y { total_h - cy } else { cy } + options.origin[1];
        let x_at = |px: u32| (f64::from(px) * options.pixel_mm + options.origin[0]) * k;
        let (start, end) = (x_at(first as u32), x_at(last as u32 + 1));
        let over = options.overscan * k;
        let (from, to) = if forward {
            (start - over, end + over)
        } else {
            (end + over, start - over)
        };
        let my = my * k;
        let travel = format!("G0 X{} Y{}", w.n(from), w.n(my));
        w.line(&travel);
        let lead = format!("G1 X{} S0{line_feed}", w.n(if forward { start } else { end }));
        w.line(&lead);
        // Runs of equal power, in the direction of travel.
        let mut runs: Vec<(u32, u32, u32)> = Vec::new();
        let mut i = first;
        while i <= last {
            let s = powers[i];
            let mut j = i;
            while j < last && powers[j + 1] == s {
                j += 1;
            }
            runs.push((i as u32, j as u32 + 1, s));
            i = j + 1;
        }
        if !forward {
            runs.reverse();
        }
        for (a, b, s) in runs {
            let x = if forward { x_at(b) } else { x_at(a) };
            let line = format!("G1 X{} S{s}", w.n(x));
            w.line(&line);
        }
        let out = format!("G1 X{} S0", w.n(to));
        w.line(&out);
        if options.bidirectional {
            forward = !forward;
        }
    }
    w.line("M5");
    w.line("G0 X0 Y0");
    w.line("M2");
    let _ = width;
    w.s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::check;
    use dither_base::Path;

    fn sample() -> PathSet {
        PathSet {
            width: 50.0,
            height: 50.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
                    closed: true,
                    ..Path::default()
                },
                Path {
                    points: vec![[25.0, 25.0]],
                    layer: 1,
                    ..Path::default()
                },
            ],
            layers: Vec::new(),
        }
    }

    #[test]
    fn every_tool_gives_valid_lines() {
        let placement = Placement::scale(0.5, 50.0, 50.0);
        for tool in [
            Tool::Laser {
                power: 0.8,
                dynamic: true,
            },
            Tool::Pen {
                up: 5.0,
                down: -0.5,
                plunge_feed: 300.0,
            },
            Tool::Servo {
                up: 30,
                down: 90,
                dwell_ms: 150,
            },
        ] {
            for units in [GcodeUnits::Millimeters, GcodeUnits::Inches] {
                let options = GcodeOptions {
                    units,
                    pause_between_layers: true,
                    travel_feed: Some(6000.0),
                    ..GcodeOptions::new(placement, tool.clone())
                };
                let text = String::from_utf8(gcode(&sample(), &options)).unwrap();
                let lines = check::gcode(&text).unwrap();
                assert!(lines.iter().any(|l| l.starts_with("G1 X")), "{text}");
                assert!(lines.contains(&"M0".to_string()));
            }
        }
        let laser = GcodeOptions::new(
            placement,
            Tool::Laser {
                power: 0.8,
                dynamic: true,
            },
        );
        let text = String::from_utf8(gcode(&sample(), &laser)).unwrap();
        // Page height 25 mm, flipped: (0, 0) lands at y = 25.
        assert!(
            text.contains("G0 X0 Y25\nG1 X5 Y25 S800 F1500\nG1 X5 Y20\nG1 X0 Y25\nS0\n"),
            "{text}"
        );
        assert!(text.starts_with("; dither-every-thing vector G-code (GRBL)\nG21 G90 G17 G94\nM4 S0\n"));
    }

    #[test]
    fn raster_lines_modulate_power_per_run() {
        let ink = Plane::from_fn(10, 3, |x, y| {
            if y == 1 {
                0.0
            } else if x < 5 {
                1.0
            } else {
                0.5
            }
        });
        let options = RasterGcodeOptions {
            pixel_mm: 1.0,
            overscan: 1.0,
            power: (0.0, 1.0),
            ..RasterGcodeOptions::default()
        };
        let text = String::from_utf8(gcode_raster(&ink, &options)).unwrap();
        let lines = check::gcode(&text).unwrap();
        // Two inked rows (the blank one is skipped), each with two power runs.
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.starts_with("G0 X") && *l != "G0 X0 Y0")
                .count(),
            2
        );
        assert!(
            text.contains("G0 X-1 Y2.5\nG1 X0 S0 F3000\nG1 X5 S1000\nG1 X10 S500\nG1 X11 S0\n"),
            "{text}"
        );
        // The second row runs back.
        assert!(
            text.contains("G0 X11 Y0.5\nG1 X10 S0 F3000\nG1 X5 S500\nG1 X0 S1000\nG1 X-1 S0\n"),
            "{text}"
        );
    }
}
