//! DXF R12 (AC1009) for CNC and cutting software: one layer per pen in the LAYER table and every
//! path as a `POLYLINE` with `VERTEX` entities, which every DXF reader understands. Units are mm,
//! with y up as CAD expects.

use std::fmt::Write;

use dither_base::PathSet;

use super::{by_layer, num, pen};
use crate::Placement;

#[derive(Debug, Clone, PartialEq)]
pub struct DxfOptions {
    pub placement: Placement,
    /// Put the origin at the bottom-left with y up.
    pub flip_y: bool,
    pub precision: usize,
}

impl DxfOptions {
    pub fn new(placement: Placement) -> Self {
        Self {
            placement,
            flip_y: true,
            precision: 4,
        }
    }
}

/// A layer name R12 accepts: letters, digits, `$`, `-` and `_`, upper case.
fn layer_name(name: &str, n: usize) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "$-_".contains(c) {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .take(31)
        .collect();
    if cleaned.is_empty() {
        format!("PEN{}", n + 1)
    } else {
        cleaned
    }
}

/// The nearest of AutoCAD's seven basic colors: 1 red, 2 yellow, 3 green, 4 cyan, 5 blue,
/// 6 magenta, 7 white or black.
fn aci(color: u32) -> u8 {
    let rgb = super::rgb_unit(color);
    let [r, g, b] = rgb;
    const BASIC: [(u8, [f32; 3]); 7] = [
        (1, [1.0, 0.0, 0.0]),
        (2, [1.0, 1.0, 0.0]),
        (3, [0.0, 1.0, 0.0]),
        (4, [0.0, 1.0, 1.0]),
        (5, [0.0, 0.0, 1.0]),
        (6, [1.0, 0.0, 1.0]),
        (7, [0.0, 0.0, 0.0]),
    ];
    // Grays, black and white are all color 7.
    if (r - g).abs() < 0.1 && (g - b).abs() < 0.1 {
        return 7;
    }
    BASIC
        .iter()
        .min_by(|x, y| {
            let d = |c: [f32; 3]| (c[0] - rgb[0]).powi(2) + (c[1] - rgb[1]).powi(2) + (c[2] - rgb[2]).powi(2);
            d(x.1).total_cmp(&d(y.1))
        })
        .map_or(7, |c| c.0)
}

fn pair(s: &mut String, code: i32, value: &str) {
    let _ = write!(s, "{code:>3}\r\n{value}\r\n");
}

/// Paths as DXF R12 polylines on a layer per pen.
pub fn dxf(set: &PathSet, options: &DxfOptions) -> Vec<u8> {
    let place = &options.placement;
    let p = options.precision;
    let height = place.page[1];
    let at = |q: [f32; 2]| {
        let [x, y] = place.map(q);
        [x, if options.flip_y { height - y } else { y }]
    };
    let groups = by_layer(set);
    let names: Vec<(String, u8)> = groups
        .iter()
        .enumerate()
        .map(|(n, (l, _))| {
            let pen = pen(&set.layers, *l);
            (layer_name(&pen.name, n), aci(pen.color))
        })
        .collect();
    let mut s = String::new();
    pair(&mut s, 0, "SECTION");
    pair(&mut s, 2, "HEADER");
    pair(&mut s, 9, "$ACADVER");
    pair(&mut s, 1, "AC1009");
    pair(&mut s, 9, "$EXTMIN");
    pair(&mut s, 10, "0.0");
    pair(&mut s, 20, "0.0");
    pair(&mut s, 9, "$EXTMAX");
    pair(&mut s, 10, &num(place.page[0], p));
    pair(&mut s, 20, &num(place.page[1], p));
    pair(&mut s, 0, "ENDSEC");
    pair(&mut s, 0, "SECTION");
    pair(&mut s, 2, "TABLES");
    pair(&mut s, 0, "TABLE");
    pair(&mut s, 2, "LTYPE");
    pair(&mut s, 70, "1");
    pair(&mut s, 0, "LTYPE");
    pair(&mut s, 2, "CONTINUOUS");
    pair(&mut s, 70, "0");
    pair(&mut s, 3, "Solid line");
    pair(&mut s, 72, "65");
    pair(&mut s, 73, "0");
    pair(&mut s, 40, "0.0");
    pair(&mut s, 0, "ENDTAB");
    pair(&mut s, 0, "TABLE");
    pair(&mut s, 2, "LAYER");
    pair(&mut s, 70, &names.len().max(1).to_string());
    for (name, color) in &names {
        pair(&mut s, 0, "LAYER");
        pair(&mut s, 2, name);
        pair(&mut s, 70, "0");
        pair(&mut s, 62, &color.to_string());
        pair(&mut s, 6, "CONTINUOUS");
    }
    pair(&mut s, 0, "ENDTAB");
    pair(&mut s, 0, "ENDSEC");
    pair(&mut s, 0, "SECTION");
    pair(&mut s, 2, "ENTITIES");
    for ((_, paths), (name, _)) in groups.iter().zip(&names) {
        for path in paths {
            if path.points.len() == 1 {
                let [x, y] = at(path.points[0]);
                pair(&mut s, 0, "POINT");
                pair(&mut s, 8, name);
                pair(&mut s, 10, &num(x, p));
                pair(&mut s, 20, &num(y, p));
                pair(&mut s, 30, "0.0");
                continue;
            }
            pair(&mut s, 0, "POLYLINE");
            pair(&mut s, 8, name);
            pair(&mut s, 66, "1");
            pair(&mut s, 10, "0.0");
            pair(&mut s, 20, "0.0");
            pair(&mut s, 30, "0.0");
            pair(&mut s, 70, if path.closed { "1" } else { "0" });
            for &q in &path.points {
                let [x, y] = at(q);
                pair(&mut s, 0, "VERTEX");
                pair(&mut s, 8, name);
                pair(&mut s, 10, &num(x, p));
                pair(&mut s, 20, &num(y, p));
                pair(&mut s, 30, "0.0");
            }
            pair(&mut s, 0, "SEQEND");
            pair(&mut s, 8, name);
        }
    }
    pair(&mut s, 0, "ENDSEC");
    pair(&mut s, 0, "EOF");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Path, PenLayer};

    #[test]
    fn dxf_is_pairs_of_codes_and_values_with_balanced_sections() {
        let set = PathSet {
            width: 20.0,
            height: 20.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
                    closed: true,
                    ..Path::default()
                },
                Path {
                    points: vec![[5.0, 5.0]],
                    layer: 1,
                    ..Path::default()
                },
            ],
            layers: vec![
                PenLayer {
                    name: "cut outline".into(),
                    color: 0xff0000,
                    width: 0.1,
                },
                PenLayer {
                    name: "mark".into(),
                    color: 0x0000ff,
                    width: 0.1,
                },
            ],
        };
        let text = String::from_utf8(dxf(&set, &DxfOptions::new(Placement::scale(1.0, 20.0, 20.0)))).unwrap();
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines.last(), Some(&""));
        let lines = &lines[..lines.len() - 1];
        assert_eq!(lines.len() % 2, 0);
        let mut depth = 0;
        let mut entities = Vec::new();
        for pair in lines.chunks(2) {
            let code: i32 = pair[0].trim().parse().expect("a group code");
            if code == 0 {
                match pair[1] {
                    "SECTION" => depth += 1,
                    "ENDSEC" => depth -= 1,
                    other => entities.push(other),
                }
            }
            if matches!(code, 10 | 20 | 30 | 40) {
                pair[1].parse::<f64>().expect("a coordinate");
            }
        }
        assert_eq!(depth, 0);
        assert_eq!(entities.iter().filter(|e| **e == "VERTEX").count(), 3);
        assert_eq!(entities.last(), Some(&"EOF"));
        assert!(text.contains("CUT_OUTLINE\r\n 70\r\n0\r\n 62\r\n1\r\n"));
        assert!(text.contains("  0\r\nPOINT\r\n  8\r\nMARK\r\n"));
    }
}
