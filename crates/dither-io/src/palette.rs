//! Palettes from images: swatch strips, Lospec PNGs, screenshots of a palette.

use std::collections::HashSet;
use std::io::Cursor;

use dither_color::{MAX_COLORS, Rgb8};
use image::ImageReader;

use crate::Error;
use crate::decode::limits;

/// The distinct colors of an image in the order they first appear (rows top to bottom), at most
/// 256. Pixels under half alpha are skipped. Samples are taken as stored, without color
/// management, since palette files mean the numbers in them.
pub fn palette_from_image(bytes: &[u8]) -> Result<Vec<Rgb8>, Error> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?;
    if reader.format().is_none() {
        return Err(Error::UnknownFormat);
    }
    reader.limits(limits());
    let rgba = reader.decode()?.into_rgba8();
    let mut seen = HashSet::new();
    let mut colors = Vec::new();
    for p in rgba.pixels() {
        if p.0[3] < 128 {
            continue;
        }
        let color = Rgb8::new(p.0[0], p.0[1], p.0[2]);
        if seen.insert(color) {
            if colors.len() == MAX_COLORS {
                let more = rgba
                    .pixels()
                    .filter(|p| p.0[3] >= 128)
                    .map(|p| Rgb8::new(p.0[0], p.0[1], p.0[2]))
                    .collect::<HashSet<_>>()
                    .len();
                return Err(Error::TooManyColors(more));
            }
            colors.push(color);
        }
    }
    if colors.is_empty() {
        return Err(Error::Invalid("the image has no opaque pixels".into()));
    }
    Ok(colors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EncodeOptions, encode_png_with};
    use dither_base::{Image, Layout, Plane, Transfer};
    use dither_color::{Indexed, Palette};

    #[test]
    fn colors_come_in_first_seen_order() {
        let palette = Palette::named("pico-8").unwrap();
        let order = [3u8, 1, 3, 0, 15, 1];
        let indexed = Indexed::new(Plane::from_fn(6, 2, |x, _| order[x as usize]), palette.clone());
        let png = encode_png_with((&indexed).into(), &EncodeOptions::default())
            .unwrap()
            .bytes;
        let colors = palette_from_image(&png).unwrap();
        let expected: Vec<Rgb8> = [3, 1, 0, 15].iter().map(|&i| palette.colors()[i]).collect();
        assert_eq!(colors, expected);
    }

    #[test]
    fn too_many_colors_fail() {
        let plane = |f: fn(u32, u32) -> f32| Plane::from_fn(32, 16, f);
        let image = Image::new(
            Layout::Rgb,
            Transfer::Srgb,
            vec![
                plane(|x, _| x as f32 / 31.0),
                plane(|_, y| y as f32 / 15.0),
                plane(|_, _| 0.5),
            ],
        )
        .unwrap();
        let png = encode_png_with((&image).into(), &EncodeOptions::default())
            .unwrap()
            .bytes;
        assert!(matches!(palette_from_image(&png), Err(Error::TooManyColors(512))));
    }
}
