//! SVG rasterization through `resvg` (Apache-2.0 OR MIT), behind the `svg` feature. Files never
//! reach the filesystem: external images are not loaded, only data URLs.

use dither_base::{Image, Layout};
use image::{DynamicImage, RgbaImage};

use crate::decode::{MAX_ALLOC, MAX_SIDE, SvgOptions, finish};
use crate::{DecodeOptions, Decoded, Error};

/// Whether text looks like SVG: XML whose first element, within the first 4 KiB, is `<svg`.
pub(crate) fn looks_like_svg(text: &[u8]) -> bool {
    if text.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let head = &text[..text.len().min(4096)];
    head.starts_with(b"<") && head.windows(4).any(|w| w == b"<svg")
}

/// Rasterizes an SVG (or gzip-compressed SVGZ) at the size it declares times `options.scale`, or
/// fitted to `options.fit`, into linear light with straight alpha.
pub fn rasterize_svg(bytes: &[u8], options: &SvgOptions) -> Result<Decoded, Error> {
    let mut opt = resvg::usvg::Options {
        dpi: options.dpi,
        resources_dir: None,
        ..resvg::usvg::Options::default()
    };
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if let Some(fonts) = &options.fonts {
        opt.fontdb = fonts.database();
    }
    let tree = resvg::usvg::Tree::from_data(bytes, &opt).map_err(|e| Error::Invalid(format!("SVG: {e}")))?;
    let size = tree.size();
    let (sx, sy) = match options.fit {
        Some((w, h)) => {
            let s = (w as f32 / size.width()).min(h as f32 / size.height());
            (s, s)
        }
        None => (options.scale, options.scale),
    };
    let (width, height) = ((size.width() * sx).ceil(), (size.height() * sy).ceil());
    if !(width >= 1.0 && height >= 1.0) || width > MAX_SIDE as f32 || height > MAX_SIDE as f32 {
        return Err(Error::TooLarge {
            width: width.max(0.0) as u64,
            height: height.max(0.0) as u64,
            limit: MAX_SIDE,
        });
    }
    let (width, height) = (width as u32, height as u32);
    if u64::from(width) * u64::from(height) * 4 > MAX_ALLOC {
        return Err(Error::Limit(format!("a {width}×{height} raster")));
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| Error::Limit(format!("a {width}×{height} raster")))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    // tiny-skia is premultiplied; images here are straight.
    let data: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let picture = RgbaImage::from_raw(width, height, data).ok_or_else(|| Error::Invalid("SVG raster size".into()))?;
    let mut decoded = finish(
        DynamicImage::ImageRgba8(picture),
        None,
        "svg",
        &DecodeOptions {
            color_management: false,
            ..DecodeOptions::default()
        },
    )?;
    // A drawing that covers its canvas reads as opaque; one that does not keeps its alpha.
    if decoded.image.layout() == Layout::Rgb && pixmap.pixels().iter().any(|p| p.alpha() < 255) {
        decoded.image = Image::new(Layout::Rgba, decoded.image.transfer(), decoded.image.into_planes())?;
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_with;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect x="0" y="0" width="10" height="10" fill="#ff0000"/>
        <image href="/etc/passwd" width="5" height="5"/>
    </svg>"##;

    #[test]
    fn rasterizes_at_scale() {
        let decoded = rasterize_svg(
            SQUARE.as_bytes(),
            &SvgOptions {
                scale: 2.0,
                ..SvgOptions::default()
            },
        )
        .unwrap();
        let image = decoded.image;
        assert_eq!((image.width(), image.height()), (40, 20));
        assert_eq!(image.layout(), Layout::Rgba);
        assert!((image.planes()[0].get(5, 5) - 1.0).abs() < 1e-6);
        assert_eq!(image.alpha().unwrap().get(30, 5), 0.0);
        let through_decode = decode_with(SQUARE.as_bytes(), &DecodeOptions::default()).unwrap();
        assert_eq!(through_decode.format, "svg");
    }

    #[test]
    fn rejects_huge_and_broken_files() {
        let huge = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="10"/>"#;
        assert!(matches!(
            rasterize_svg(huge.as_bytes(), &SvgOptions::default()),
            Err(Error::TooLarge { .. })
        ));
        assert!(rasterize_svg(b"<svg", &SvgOptions::default()).is_err());
    }
}
