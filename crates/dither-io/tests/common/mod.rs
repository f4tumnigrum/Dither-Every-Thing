#![allow(dead_code, reason = "each test file uses some of these")]

use dither_base::{Image, Layout, Plane, Transfer};
use dither_color::transfer::{decode_u8, encode_u8};
use dither_color::{Indexed, Palette, Rgb8};

/// An indexed picture cycling through every palette entry.
pub fn indexed(palette: &str, width: u32, height: u32) -> Indexed {
    let palette = Palette::named(palette).unwrap();
    let len = palette.len() as u32;
    Indexed::new(
        Plane::from_fn(width, height, |x, y| ((x * 7 + y * 3) % len) as u8),
        palette,
    )
}

/// The sRGB color each pixel of an indexed picture shows.
pub fn colors_of(indexed: &Indexed) -> Vec<Rgb8> {
    let colors = indexed.palette().colors();
    indexed
        .indices()
        .as_slice()
        .iter()
        .map(|&i| colors[usize::from(i)])
        .collect()
}

/// A linear-light image whose samples are exact 8-bit sRGB code values.
pub fn image(layout: Layout, width: u32, height: u32) -> Image {
    let code = |x: u32, y: u32, c: u32| ((x * 37 + y * 91 + c * 53) % 256) as u8;
    let planes = (0..layout.channels() as u32)
        .map(|c| {
            Plane::from_fn(width, height, |x, y| {
                let v = code(x, y, c);
                if layout.has_alpha() && c as usize == layout.channels() - 1 {
                    f32::from(v) / 255.0
                } else {
                    decode_u8(v)
                }
            })
        })
        .collect();
    Image::new(layout, Transfer::Linear, planes).unwrap()
}

/// A linear-light image with 16-bit sRGB code values that 8 bits cannot hold.
pub fn image16(layout: Layout, width: u32, height: u32) -> (Image, Vec<Vec<u16>>) {
    let code = |x: u32, y: u32, c: u32| ((x * 4099 + y * 12_007 + c * 977) % 65_536) as u16;
    let mut codes = Vec::new();
    let planes = (0..layout.channels() as u32)
        .map(|c| {
            let alpha = layout.has_alpha() && c as usize == layout.channels() - 1;
            codes.push(
                (0..height)
                    .flat_map(|y| (0..width).map(move |x| code(x, y, c)))
                    .collect(),
            );
            Plane::from_fn(width, height, |x, y| {
                let v = code(x, y, c);
                if alpha {
                    f32::from(v) / 65535.0
                } else {
                    dither_color::transfer::decode_u16(v)
                }
            })
        })
        .collect();
    (Image::new(layout, Transfer::Linear, planes).unwrap(), codes)
}

/// Each pixel of a decoded image as sRGB with alpha (255 when opaque).
pub fn rgba_of(image: &Image) -> Vec<[u8; 4]> {
    let n = (image.width() * image.height()) as usize;
    let planes = image.planes();
    let color = image.layout().color_channels();
    (0..n)
        .map(|i| {
            let c = |k: usize| encode_u8(planes[if color == 1 { 0 } else { k }].as_slice()[i]);
            let a = image
                .alpha()
                .map_or(255, |p| (p.as_slice()[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            [c(0), c(1), c(2), a]
        })
        .collect()
}

pub fn rgb_of(image: &Image) -> Vec<Rgb8> {
    rgba_of(image)
        .into_iter()
        .map(|[r, g, b, _]| Rgb8::new(r, g, b))
        .collect()
}

/// The 16-bit sRGB code values of a decoded image's planes.
pub fn codes16(image: &Image) -> Vec<Vec<u16>> {
    let color = image.layout().color_channels();
    image
        .planes()
        .iter()
        .enumerate()
        .map(|(c, p)| {
            p.as_slice()
                .iter()
                .map(|&v| {
                    if c < color {
                        (dither_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0)) * 65535.0 + 0.5) as u16
                    } else {
                        (v * 65535.0 + 0.5) as u16
                    }
                })
                .collect()
        })
        .collect()
}
