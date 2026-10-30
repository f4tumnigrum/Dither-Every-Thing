//! PDF through `pdf-writer`: one page, strokes or dots per pen layer, in RGB, CMYK, or one
//! Separation (spot) color space per pen for screen printing and Riso masters.

use dither_base::{PathSet, PenLayer, PointSet};
use pdf_writer::types::{LineCapStyle, LineJoinStyle, OverprintMode};
use pdf_writer::writers::ColorSpace;
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};

use super::{by_layer, cmyk_of, pen, rgb_unit, stroke_points, stroke_width};
use crate::Placement;

/// Points per mm.
const PT: f32 = 72.0 / 25.4;

/// The color space ink is described in.
#[derive(Debug, Clone, PartialEq)]
pub enum PdfColor {
    /// DeviceRGB from each pen's color.
    Rgb,
    /// DeviceCMYK, from each pen's color or from `cmyk` by layer where given.
    Cmyk { cmyk: Vec<[f32; 4]> },
    /// A Separation color space per pen, named by the pen, with a CMYK stand-in for screens.
    /// Separations overprint, as inks on a press do.
    Separation { cmyk: Vec<[f32; 4]> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfOptions {
    pub placement: Placement,
    pub color: PdfColor,
    /// Use layer widths; false draws thin lines.
    pub widths: bool,
    pub title: Option<String>,
}

impl PdfOptions {
    pub fn new(placement: Placement) -> Self {
        Self {
            placement,
            color: PdfColor::Rgb,
            widths: true,
            title: None,
        }
    }
}

/// How each layer's ink is set in the content stream.
enum Ink {
    Rgb([f32; 3]),
    Cmyk([f32; 4]),
    /// A resource name and the CMYK stand-in.
    Spot(String, [f32; 4]),
}

fn inks(pens: &[(u16, PenLayer)], color: &PdfColor) -> Vec<Ink> {
    let cmyk_for = |table: &[[f32; 4]], layer: u16, pen: &PenLayer| {
        table
            .get(usize::from(layer))
            .copied()
            .unwrap_or_else(|| cmyk_of(pen.color))
    };
    pens.iter()
        .enumerate()
        .map(|(n, (layer, pen))| match color {
            PdfColor::Rgb => Ink::Rgb(rgb_unit(pen.color)),
            PdfColor::Cmyk { cmyk } => Ink::Cmyk(cmyk_for(cmyk, *layer, pen)),
            PdfColor::Separation { cmyk } => Ink::Spot(format!("Ink{n}"), cmyk_for(cmyk, *layer, pen)),
        })
        .collect()
}

fn set_ink(content: &mut Content, ink: &Ink, fill: bool) {
    match (ink, fill) {
        (Ink::Rgb([r, g, b]), false) => {
            content.set_stroke_rgb(*r, *g, *b);
        }
        (Ink::Rgb([r, g, b]), true) => {
            content.set_fill_rgb(*r, *g, *b);
        }
        (Ink::Cmyk([c, m, y, k]), false) => {
            content.set_stroke_cmyk(*c, *m, *y, *k);
        }
        (Ink::Cmyk([c, m, y, k]), true) => {
            content.set_fill_cmyk(*c, *m, *y, *k);
        }
        (Ink::Spot(name, _), false) => {
            content.set_stroke_color_space(Name(name.as_bytes()));
            content.set_stroke_color([1.0]);
        }
        (Ink::Spot(name, _), true) => {
            content.set_fill_color_space(Name(name.as_bytes()));
            content.set_fill_color([1.0]);
        }
    }
}

/// Writes the document around a content stream that draws in mm with y down.
fn document(options: &PdfOptions, pens: &[(u16, PenLayer)], inks: &[Ink], draw: impl FnOnce(&mut Content)) -> Vec<u8> {
    let [w_mm, h_mm] = options.placement.page;
    let (w, h) = (w_mm as f32 * PT, h_mm as f32 * PT);
    let mut pdf = Pdf::new();
    let (catalog, tree, page_id, content_id, gs_id, info_id) = (
        Ref::new(1),
        Ref::new(2),
        Ref::new(3),
        Ref::new(4),
        Ref::new(5),
        Ref::new(6),
    );
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree).kids([page_id]).count(1);
    let spots = inks.iter().any(|i| matches!(i, Ink::Spot(..)));
    {
        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, w, h));
        page.trim_box(Rect::new(0.0, 0.0, w, h));
        page.parent(tree);
        page.contents(content_id);
        let mut resources = page.resources();
        if spots {
            let mut spaces = resources.color_spaces();
            for ((_, pen), ink) in pens.iter().zip(inks) {
                let Ink::Spot(name, cmyk) = ink else { continue };
                let mut sep = spaces
                    .insert(Name(name.as_bytes()))
                    .start::<ColorSpace>()
                    .separation(Name(pen.name.as_bytes()));
                sep.alternate_color_space().device_cmyk();
                let mut tint = sep.tint_exponential();
                tint.domain([0.0, 1.0]);
                tint.c0([0.0, 0.0, 0.0, 0.0]);
                tint.c1(*cmyk);
                tint.n(1.0);
                tint.finish();
                sep.finish();
            }
            spaces.finish();
            resources.ext_g_states().pair(Name(b"Over"), gs_id);
        }
        resources.finish();
        page.finish();
    }
    if spots {
        pdf.ext_graphics(gs_id)
            .overprint(true)
            .overprint_fill(true)
            .overprint_mode(OverprintMode::IgnoreZeroChannel);
    }
    if let Some(title) = &options.title {
        pdf.document_info(info_id).title(pdf_writer::TextStr(title));
    } else {
        pdf.document_info(info_id)
            .producer(pdf_writer::TextStr("dither-every-thing"));
    }
    let mut content = Content::new();
    // From mm with y down to points with y up.
    content.transform([PT, 0.0, 0.0, -PT, 0.0, h]);
    if spots {
        content.set_parameters(Name(b"Over"));
    }
    draw(&mut content);
    pdf.stream(content_id, &content.finish());
    pdf.finish()
}

/// Paths as strokes, a pen at a time.
pub fn pdf(set: &PathSet, options: &PdfOptions) -> Vec<u8> {
    let groups = by_layer(set);
    let pens: Vec<(u16, PenLayer)> = groups.iter().map(|(l, _)| (*l, pen(&set.layers, *l))).collect();
    let inks = inks(&pens, &options.color);
    let place = options.placement;
    let widths = options.widths;
    document(options, &pens, &inks, |content| {
        content.set_line_cap(LineCapStyle::RoundCap);
        content.set_line_join(LineJoinStyle::RoundJoin);
        for (((_, paths), (_, pen)), ink) in groups.iter().zip(&pens).zip(&inks) {
            set_ink(content, ink, false);
            let mut current = f32::NAN;
            for path in paths {
                let width = if widths {
                    place.length(stroke_width(path, pen)) as f32
                } else {
                    0.1
                };
                if width.to_bits() != current.to_bits() {
                    content.set_line_width(width);
                    current = width;
                }
                let mut points = stroke_points(path).map(|q| place.map(q));
                let Some([x, y]) = points.next() else { continue };
                content.move_to(x as f32, y as f32);
                let mut any = false;
                for [x, y] in points {
                    content.line_to(x as f32, y as f32);
                    any = true;
                }
                if !any {
                    // A dot: a zero-length line with round caps.
                    content.line_to(x as f32, y as f32);
                }
                content.stroke();
            }
        }
    })
}

/// Dots as filled circles, an ink at a time: a point's color indexes `inks` (black beyond them).
pub fn pdf_points(set: &PointSet, inks_by_color: &[PenLayer], options: &PdfOptions) -> Vec<u8> {
    // Bézier handles for a quarter circle.
    const K: f32 = 0.552_284_8;
    let mut colors: Vec<u16> = set.points.iter().map(|q| q.color).collect();
    colors.sort_unstable();
    colors.dedup();
    let pens: Vec<(u16, PenLayer)> = colors.iter().map(|&c| (c, pen(inks_by_color, c))).collect();
    let inks = inks(&pens, &options.color);
    let place = options.placement;
    document(options, &pens, &inks, |content| {
        for ((color, _), ink) in pens.iter().zip(&inks) {
            set_ink(content, ink, true);
            for q in set.points.iter().filter(|q| q.color == *color) {
                let [cx, cy] = place.map([q.x, q.y]);
                let (cx, cy) = (cx as f32, cy as f32);
                let r = place.length(q.radius.max(0.0)) as f32;
                let k = r * K;
                content.move_to(cx + r, cy);
                content.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
                content.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
                content.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
                content.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
                content.close_path();
            }
            content.fill_nonzero();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::check;
    use dither_base::{Path, Point};

    fn sample() -> PathSet {
        PathSet {
            width: 200.0,
            height: 100.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [100.0, 50.0]],
                    ..Path::default()
                },
                Path {
                    points: vec![[10.0, 10.0], [20.0, 10.0], [15.0, 20.0]],
                    closed: true,
                    layer: 1,
                    width: 3.0,
                },
            ],
            layers: vec![
                PenLayer {
                    name: "Fluorescent Pink".into(),
                    color: 0xff48b0,
                    width: 1.0,
                },
                PenLayer {
                    name: "Teal".into(),
                    color: 0x00838a,
                    width: 1.0,
                },
            ],
        }
    }

    #[test]
    fn every_color_space_gives_a_valid_pdf() {
        let placement = Placement::fit(200.0, 100.0, [297.0, 210.0], 10.0);
        for color in [
            PdfColor::Rgb,
            PdfColor::Cmyk { cmyk: Vec::new() },
            PdfColor::Separation {
                cmyk: vec![[0.0, 0.75, 0.0, 0.0]],
            },
        ] {
            let spot = matches!(color, PdfColor::Separation { .. });
            let options = PdfOptions {
                color,
                title: Some("Plot".into()),
                ..PdfOptions::new(placement)
            };
            let bytes = pdf(&sample(), &options);
            let objects = check::pdf(&bytes).unwrap();
            assert!(objects >= 5);
            let text = String::from_utf8_lossy(&bytes);
            assert!(text.contains("/MediaBox [0 0 841.8898 595.2756"), "{text}");
            if spot {
                assert!(text.contains("/Separation /Fluorescent#20Pink /DeviceCMYK"));
                assert!(text.contains("/OP true"));
            }
        }
    }

    #[test]
    fn dots_fill_circles() {
        let set = PointSet {
            width: 10.0,
            height: 10.0,
            points: vec![Point {
                x: 5.0,
                y: 5.0,
                radius: 1.0,
                color: 0,
            }],
        };
        let bytes = pdf_points(&set, &[], &PdfOptions::new(Placement::scale(1.0, 10.0, 10.0)));
        check::pdf(&bytes).unwrap();
    }
}
