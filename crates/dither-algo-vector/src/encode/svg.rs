//! SVG with one Inkscape layer per pen, so plotter software (and Inkscape's AxiDraw tools) can
//! plot or hide each pen on its own. Sizes are in mm and the view box is in mm too.

use std::fmt::Write;

use dither_base::{PathSet, PenLayer, PointSet};

use super::{by_layer, num, pen, stroke_width};
use crate::Placement;

#[derive(Debug, Clone, PartialEq)]
pub struct SvgOptions {
    pub placement: Placement,
    /// Decimals of mm.
    pub precision: usize,
    /// A paper rectangle behind everything, `0xRRGGBB`.
    pub background: Option<u32>,
    /// Draw strokes of the layer's width; false draws hairlines for previews of plots.
    pub widths: bool,
}

impl SvgOptions {
    pub fn new(placement: Placement) -> Self {
        Self {
            placement,
            precision: 3,
            background: None,
            widths: true,
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn header(options: &SvgOptions) -> String {
    let p = options.precision;
    let [w, h] = options.placement.page;
    let (w, h) = (num(w, p), num(h, p));
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" \
         version=\"1.1\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">"
    );
    if let Some(bg) = options.background {
        let _ = writeln!(
            s,
            "<rect x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" fill=\"#{bg:06x}\"/>"
        );
    }
    s
}

fn open_layer(s: &mut String, n: usize, pen: &PenLayer) {
    let _ = writeln!(
        s,
        "<g inkscape:groupmode=\"layer\" inkscape:label=\"{} {}\" id=\"layer{}\">",
        n + 1,
        escape(&pen.name),
        n + 1
    );
}

/// Paths as SVG strokes, one layer group per pen in layer order.
pub fn svg(set: &PathSet, options: &SvgOptions) -> Vec<u8> {
    let p = options.precision;
    let place = &options.placement;
    let mut s = header(options);
    for (n, (layer, paths)) in by_layer(set).into_iter().enumerate() {
        let pen = pen(&set.layers, layer);
        open_layer(&mut s, n, &pen);
        let _ = writeln!(
            s,
            "<g fill=\"none\" stroke=\"#{:06x}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"{}\">",
            pen.color & 0xff_ffff,
            num(
                place
                    .length(if options.widths { pen.width.max(0.0) } else { 0.0 })
                    .max(0.01),
                p
            )
        );
        for path in paths {
            let mut d = String::new();
            for (i, q) in path.points.iter().enumerate() {
                let [x, y] = place.map(*q);
                let _ = write!(d, "{}{} {}", if i == 0 { "M" } else { " L" }, num(x, p), num(y, p));
            }
            if path.points.len() == 1 {
                // A dot: a zero-length stroke that round caps draw as a disc.
                let [x, y] = place.map(path.points[0]);
                let _ = write!(d, " L{} {}", num(x, p), num(y, p));
            }
            if path.closed {
                d.push_str(" Z");
            }
            let own = path.width > 0.0 && options.widths && path.width.to_bits() != pen.width.to_bits();
            if own {
                let w = num(place.length(stroke_width(path, &pen)), p);
                let _ = writeln!(s, "<path d=\"{d}\" stroke-width=\"{w}\"/>");
            } else {
                let _ = writeln!(s, "<path d=\"{d}\"/>");
            }
        }
        s.push_str("</g>\n</g>\n");
    }
    s.push_str("</svg>\n");
    s.into_bytes()
}

/// Dots as filled circles, one layer per ink: a point's color indexes `inks` (black beyond them).
pub fn svg_points(set: &PointSet, inks: &[PenLayer], options: &SvgOptions) -> Vec<u8> {
    let p = options.precision;
    let place = &options.placement;
    let mut s = header(options);
    let mut colors: Vec<u16> = set.points.iter().map(|q| q.color).collect();
    colors.sort_unstable();
    colors.dedup();
    for (n, color) in colors.into_iter().enumerate() {
        let pen = pen(inks, color);
        open_layer(&mut s, n, &pen);
        let _ = writeln!(s, "<g fill=\"#{:06x}\" stroke=\"none\">", pen.color & 0xff_ffff);
        for q in set.points.iter().filter(|q| q.color == color) {
            let [x, y] = place.map([q.x, q.y]);
            let r = place.length(q.radius.max(0.0));
            let _ = writeln!(
                s,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                num(x, p),
                num(y, p),
                num(r, p)
            );
        }
        s.push_str("</g>\n</g>\n");
    }
    s.push_str("</svg>\n");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::check;
    use dither_base::{Path, Point};

    fn sample() -> PathSet {
        PathSet {
            width: 100.0,
            height: 50.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [10.0, 5.0], [20.0, 0.0]],
                    ..Path::default()
                },
                Path {
                    points: vec![[30.0, 30.0], [40.0, 30.0], [35.0, 40.0]],
                    closed: true,
                    layer: 1,
                    width: 2.0,
                },
                Path {
                    points: vec![[50.0, 25.0]],
                    ..Path::default()
                },
            ],
            layers: vec![
                PenLayer {
                    name: "Black <fine>".into(),
                    color: 0x000000,
                    width: 1.0,
                },
                PenLayer {
                    name: "Red & bold".into(),
                    color: 0xff0000,
                    width: 1.5,
                },
            ],
        }
    }

    #[test]
    fn svg_is_well_formed_with_a_layer_per_pen() {
        let options = SvgOptions {
            background: Some(0xffffff),
            ..SvgOptions::new(Placement::dpi(25.4, 100.0, 50.0))
        };
        let text = String::from_utf8(svg(&sample(), &options)).unwrap();
        let names = check::xml(&text).unwrap();
        assert_eq!(names.iter().filter(|n| *n == "path").count(), 3);
        assert_eq!(text.matches("inkscape:groupmode=\"layer\"").count(), 2);
        assert!(text.contains("width=\"100mm\" height=\"50mm\""));
        assert!(text.contains("Red &amp; bold"));
        assert!(text.contains("M30 30 L40 30 L35 40 Z"));
        assert!(text.contains("stroke=\"#ff0000\""));
    }

    #[test]
    fn point_svgs_group_by_ink() {
        let set = PointSet {
            width: 10.0,
            height: 10.0,
            points: vec![
                Point {
                    x: 1.0,
                    y: 2.0,
                    radius: 0.5,
                    color: 0,
                },
                Point {
                    x: 3.0,
                    y: 4.0,
                    radius: 0.5,
                    color: 2,
                },
            ],
        };
        let text = String::from_utf8(svg_points(
            &set,
            &[],
            &SvgOptions::new(Placement::scale(1.0, 10.0, 10.0)),
        ))
        .unwrap();
        let names = check::xml(&text).unwrap();
        assert_eq!(names.iter().filter(|n| *n == "circle").count(), 2);
        assert!(text.contains("inkscape:label=\"2 Pen 3\""));
    }
}
