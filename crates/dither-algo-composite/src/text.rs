//! Text layers: text shaped and laid out by cosmic-text (bidirectional text, CJK, complex scripts
//! through HarfRust), then filled from the glyph outlines by the same exact-area rasterizer as the
//! shape masks.
//!
//! Fonts come only from the bytes given, never from the system, and hinting is off, so a layer
//! looks the same on every machine and at every size.

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Command, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap,
};
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};

use crate::path::flatten_cubic;
use crate::shape::{TOLERANCE, rasterize};
use crate::{Contour, Error, FillRule};

/// How lines sit in the text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    /// Lines that wrap fill the box width.
    Justified,
}

/// A block of text to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer<'a> {
    pub text: &'a str,
    /// Font files (TrueType or OpenType). The first sets the family; the others fill in characters
    /// it lacks.
    pub fonts: &'a [&'a [u8]],
    /// The em size, in output pixels.
    pub size: f32,
    /// Line spacing as a multiple of the size.
    pub line_height: f32,
    /// Extra space between characters, in ems.
    pub letter_spacing: f32,
    /// Where the top left of the text box goes, in output pixels.
    pub origin: [f32; 2],
    /// The box width that lines wrap at, or `None` to break lines only at newlines.
    pub wrap_width: Option<f32>,
    pub align: Align,
    /// Turns the box around its origin, in radians (clockwise on screen).
    pub angle: f32,
    /// Linear-light RGB.
    pub color: [f32; 3],
}

impl Default for TextLayer<'_> {
    fn default() -> Self {
        Self {
            text: "",
            fonts: &[],
            size: 32.0,
            line_height: 1.2,
            letter_spacing: 0.0,
            origin: [0.0, 0.0],
            wrap_width: None,
            align: Align::Left,
            angle: 0.0,
            color: [1.0, 1.0, 1.0],
        }
    }
}

/// The text as `color` over transparency at `width × height`: an RGBA image whose alpha is the
/// coverage of the glyphs.
pub fn render_text(layer: &TextLayer<'_>, width: u32, height: u32, cancel: &CancelToken) -> Result<Image, Error> {
    let coverage = text_coverage(layer, width, height, cancel)?;
    let mut planes: Vec<Plane<f32>> = layer.color.iter().map(|&c| Plane::new(width, height, c)).collect();
    planes.push(coverage);
    Ok(Image::new(Layout::Rgba, Transfer::Linear, planes).expect("four planes of one size"))
}

/// The glyph outlines of `layer` as polygons in output pixels.
pub fn text_contours(layer: &TextLayer<'_>, cancel: &CancelToken) -> Result<Vec<Contour>, Error> {
    if layer.fonts.is_empty() {
        return Err(Error::Font("no font given".into()));
    }
    if !(layer.size.is_finite() && layer.size > 0.0) {
        return Err(Error::Font(format!("size {} is not a positive number", layer.size)));
    }
    let mut db = cosmic_text::fontdb::Database::new();
    for font in layer.fonts {
        db.load_font_data(font.to_vec());
    }
    let Some(face) = db.faces().next() else {
        return Err(Error::Font("the first font could not be read".into()));
    };
    let family = face
        .families
        .first()
        .map(|(name, _)| name.clone())
        .ok_or_else(|| Error::Font("the font has no family name".into()))?;
    let (weight, style, stretch) = (face.weight, face.style, face.stretch);
    // A fixed locale, so nothing depends on the machine.
    let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);

    let line_height = (layer.size * layer.line_height.max(0.1)).max(1e-3);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(layer.size, line_height));
    let wrap = layer.wrap_width.filter(|w| w.is_finite() && *w > 0.0);
    buffer.set_wrap(&mut fonts, if wrap.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
    buffer.set_size(&mut fonts, wrap, None);
    let attrs = Attrs::new()
        .family(Family::Name(&family))
        .weight(weight)
        .style(style)
        .stretch(stretch)
        .letter_spacing(layer.letter_spacing)
        .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
    let align = match layer.align {
        Align::Left => cosmic_text::Align::Left,
        Align::Center => cosmic_text::Align::Center,
        Align::Right => cosmic_text::Align::Right,
        Align::Justified => cosmic_text::Align::Justified,
    };
    buffer.set_text(&mut fonts, layer.text, &attrs, Shaping::Advanced, Some(align));
    buffer.shape_until_scroll(&mut fonts, false);
    cancel.check()?;

    let (sin, cos) = libm::sincosf(layer.angle);
    let place = |x: f32, y: f32| [layer.origin[0] + x * cos - y * sin, layer.origin[1] + x * sin + y * cos];
    let mut cache = SwashCache::new();
    let mut contours = Vec::new();
    for run in buffer.layout_runs() {
        cancel.check()?;
        for glyph in run.glyphs {
            let (key, _, _) = CacheKey::new(
                glyph.font_id,
                glyph.glyph_id,
                glyph.font_size,
                (0.0, 0.0),
                glyph.font_weight,
                CacheKeyFlags::DISABLE_HINTING,
            );
            let Some(commands) = cache.get_outline_commands(&mut fonts, key) else {
                continue;
            };
            let gx = glyph.x + glyph.font_size * glyph.x_offset;
            let gy = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
            // Outlines have y up from the baseline; the image has y down.
            let point = |x: f32, y: f32| place(gx + x, gy - y);
            let mut current: Contour = Vec::new();
            let mut last = [0.0f32; 2];
            let mut flush = |current: &mut Contour| {
                if current.len() >= 3 {
                    contours.push(std::mem::take(current));
                } else {
                    current.clear();
                }
            };
            for command in commands {
                match *command {
                    Command::MoveTo(p) => {
                        flush(&mut current);
                        last = point(p.x, p.y);
                        current.push(last);
                    }
                    Command::LineTo(p) => {
                        last = point(p.x, p.y);
                        current.push(last);
                    }
                    Command::QuadTo(c, p) => {
                        let (c, p) = (point(c.x, c.y), point(p.x, p.y));
                        let two_thirds =
                            |a: [f32; 2]| [a[0] + (c[0] - a[0]) * 2.0 / 3.0, a[1] + (c[1] - a[1]) * 2.0 / 3.0];
                        flatten_cubic([last, two_thirds(last), two_thirds(p), p], TOLERANCE, &mut current);
                        last = p;
                    }
                    Command::CurveTo(c1, c2, p) => {
                        let (c1, c2, p) = (point(c1.x, c1.y), point(c2.x, c2.y), point(p.x, p.y));
                        flatten_cubic([last, c1, c2, p], TOLERANCE, &mut current);
                        last = p;
                    }
                    Command::Close => flush(&mut current),
                }
            }
            flush(&mut current);
        }
    }
    Ok(contours)
}

/// The coverage of the text, 0 to 1, at `width × height`.
pub fn text_coverage(
    layer: &TextLayer<'_>,
    width: u32,
    height: u32,
    cancel: &CancelToken,
) -> Result<Plane<f32>, Error> {
    let contours = text_contours(layer, cancel)?;
    rasterize(&contours, FillRule::NonZero, width, height, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: &[u8] = include_bytes!("../tests/fonts/SpaceMono-Regular-latin.ttf");

    fn layer(text: &str) -> TextLayer<'_> {
        TextLayer {
            text,
            fonts: &[FONT],
            size: 40.0,
            origin: [4.0, 4.0],
            ..TextLayer::default()
        }
    }

    #[test]
    fn draws_glyphs_where_the_text_is() {
        let never = CancelToken::never();
        let image = render_text(&layer("Hi"), 120, 64, &never).unwrap();
        assert_eq!(image.layout(), Layout::Rgba);
        let alpha = image.alpha().unwrap();
        let ink: f32 = alpha.as_slice().iter().sum();
        assert!(ink > 100.0, "{ink}");
        assert!(alpha.as_slice().iter().all(|&a| (0.0..=1.0).contains(&a)));
        // Space Mono advances 0.612 em: two glyphs end before x = 4 + 2 × 0.612 × 40 ≈ 53.
        let right: f32 = (60..120).map(|x| (0..64).map(|y| alpha.get(x, y)).sum::<f32>()).sum();
        assert_eq!(right, 0.0);
        // Nothing above the box.
        assert!(alpha.row(0).iter().all(|&a| a == 0.0));
    }

    #[test]
    fn more_text_more_ink_and_wrapping_moves_it_down() {
        let never = CancelToken::never();
        let ink = |l: &TextLayer<'_>| {
            text_coverage(l, 400, 200, &never)
                .unwrap()
                .as_slice()
                .iter()
                .sum::<f32>()
        };
        let one = ink(&layer("ab"));
        let two = ink(&layer("abab"));
        assert!((two / one - 2.0).abs() < 0.02, "{one} {two}");
        let wrapped = TextLayer {
            wrap_width: Some(60.0),
            ..layer("ab ab")
        };
        let coverage = text_coverage(&wrapped, 400, 200, &never).unwrap();
        let lower: f32 = (60..200).flat_map(|y| coverage.row(y).iter().copied()).sum();
        assert!(lower > 0.4 * one, "{lower}");
        assert!(matches!(
            text_coverage(
                &TextLayer {
                    fonts: &[],
                    ..layer("a")
                },
                8,
                8,
                &never
            ),
            Err(Error::Font(_))
        ));
        assert!(matches!(
            text_coverage(
                &TextLayer {
                    fonts: &[b"not a font"],
                    ..layer("a")
                },
                8,
                8,
                &never
            ),
            Err(Error::Font(_))
        ));
    }
}
