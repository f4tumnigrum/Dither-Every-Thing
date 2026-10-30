//! Color management, high-dynamic-range files, and inputs that must be refused without panicking.

mod common;

use std::io::Cursor;

use common::{indexed, rgb_of};
use dither_base::{Image, Layout, Plane, Transfer};
use dither_io::{
    ColorManagement, DecodeOptions, EncodeOptions, Error, Format, Picture, ToneMap, decode, decode_frames, decode_with,
    encode, encode_png,
};
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, Rgb32FImage};
use moxcms::{ColorProfile, ToneReprCurve};

fn tagged_png(data: &[u8], width: u32, height: u32, color: ExtendedColorType, icc: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = PngEncoder::new(&mut out);
    encoder.set_icc_profile(icc).unwrap();
    encoder.write_image(data, width, height, color).unwrap();
    out
}

fn linear_profile() -> Vec<u8> {
    let mut profile = ColorProfile::new_srgb();
    let linear = ToneReprCurve::Parametric(vec![1.0]);
    profile.red_trc = Some(linear.clone());
    profile.green_trc = Some(linear.clone());
    profile.blue_trc = Some(linear);
    profile.cicp = None;
    profile.encode().unwrap()
}

fn on() -> DecodeOptions {
    DecodeOptions::default()
}

#[test]
fn display_p3_tagged_images_convert() {
    let p3 = ColorProfile::new_display_p3().encode().unwrap();
    let png = tagged_png(&[255, 0, 0, 255, 255, 255], 2, 1, ExtendedColorType::Rgb8, p3.clone());
    let managed = decode_with(&png, &on()).unwrap();
    assert!(
        matches!(managed.color, ColorManagement::Converted { .. }),
        "{:?}",
        managed.color
    );
    assert_eq!(managed.icc.as_deref(), Some(&p3[..]));
    let [r, g, b] = [0, 1, 2].map(|c| managed.image.planes()[c].get(0, 0));
    // P3 red lies outside sRGB: more red than sRGB red, negative green and blue.
    assert!(
        (r - 1.2249).abs() < 2e-3 && (g + 0.0421).abs() < 2e-3 && (b + 0.0196).abs() < 2e-3,
        "{r} {g} {b}"
    );
    for c in 0..3 {
        assert!(
            (managed.image.planes()[c].get(1, 0) - 1.0).abs() < 1e-3,
            "white stays white"
        );
    }
    // The old entry point and the option off read the samples as sRGB, as before.
    for plain in [
        decode(&png).unwrap(),
        decode_with(
            &png,
            &DecodeOptions {
                color_management: false,
                ..on()
            },
        )
        .unwrap(),
    ] {
        assert_eq!(plain.color, ColorManagement::Ignored);
        assert_eq!(plain.image.planes()[0].get(0, 0), 1.0);
        assert_eq!(plain.image.planes()[1].get(0, 0), 0.0);
    }
}

#[test]
fn sixteen_bit_precision_is_kept_through_profiles() {
    // Linear-light samples tagged with a linear profile: every 16-bit step must survive.
    let (w, h) = (256u32, 4u32);
    let codes: Vec<u16> = (0..w * h * 3).map(|i| (i * 21 + 5) as u16).collect();
    let bytes: Vec<u8> = codes.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let png = tagged_png(&bytes, w, h, ExtendedColorType::Rgb16, linear_profile());
    let decoded = decode_with(&png, &on()).unwrap();
    assert_eq!(decoded.bits, 16);
    assert!(matches!(decoded.color, ColorManagement::Converted { .. }));
    for (i, &code) in codes.iter().enumerate() {
        let v = decoded.image.planes()[i % 3].as_slice()[i / 3];
        assert!((v - f32::from(code) / 65535.0).abs() < 0.25 / 65535.0, "{code}: {v}");
    }
    // Two neighbouring codes stay apart.
    let p = &decoded.image.planes()[0];
    assert!(p.as_slice()[1] > p.as_slice()[0]);
}

#[test]
fn srgb_and_gray_profiles() {
    let srgb = ColorProfile::new_srgb().encode().unwrap();
    let png = tagged_png(&[10, 128, 250], 1, 1, ExtendedColorType::Rgb8, srgb);
    let tagged = decode_with(&png, &on()).unwrap();
    assert_eq!(tagged.color, ColorManagement::Srgb);
    assert_eq!(rgb_of(&tagged.image), [dither_color::Rgb8::new(10, 128, 250)]);
    // Gray with gamma 1: code values are linear light.
    let gray = ColorProfile::new_gray_with_gamma(1.0).encode().unwrap();
    let png = tagged_png(&[51], 1, 1, ExtendedColorType::L8, gray.clone());
    let decoded = decode_with(&png, &on()).unwrap();
    assert_eq!(decoded.image.layout(), Layout::Gray);
    assert!((decoded.image.planes()[0].get(0, 0) - 0.2).abs() < 1e-6);
    // A gray profile on a color image cannot apply; it is reported and sRGB is used.
    let png = tagged_png(&[51, 51, 51], 1, 1, ExtendedColorType::Rgb8, gray);
    assert!(matches!(
        decode_with(&png, &on()).unwrap().color,
        ColorManagement::Unsupported(_)
    ));
    let untagged = decode_with(&encode_png(&indexed("1bit", 2, 2), 1).unwrap(), &on()).unwrap();
    assert_eq!(untagged.color, ColorManagement::Untagged);
}

fn hdr_image() -> Rgb32FImage {
    Rgb32FImage::from_fn(4, 2, |x, _| image::Rgb([x as f32 * 2.0, 0.5, 0.25]))
}

#[test]
fn exr_and_radiance_are_tone_mapped() {
    for format in [ImageFormat::OpenExr, ImageFormat::Hdr] {
        let mut bytes = Vec::new();
        DynamicImage::ImageRgb32F(hdr_image())
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        let raw = decode_with(
            &bytes,
            &DecodeOptions {
                tone_map: ToneMap::None,
                ..on()
            },
        )
        .unwrap();
        assert_eq!(raw.color, ColorManagement::Linear);
        assert_eq!(raw.tone_map, Some(ToneMap::None));
        assert!(
            (raw.image.planes()[0].get(3, 0) - 6.0).abs() < 0.05,
            "{format:?} keeps scene light"
        );
        for tone_map in [ToneMap::Clip, ToneMap::Reinhard, ToneMap::Aces] {
            let mapped = decode_with(
                &bytes,
                &DecodeOptions {
                    tone_map,
                    exposure: 1.0,
                    ..on()
                },
            )
            .unwrap();
            for plane in mapped.image.color_planes() {
                assert!(
                    plane.as_slice().iter().all(|v| (0.0..=1.0).contains(v)),
                    "{format:?} {tone_map:?}"
                );
            }
            let p = &mapped.image.planes()[0];
            assert!(
                p.get(1, 0) <= p.get(2, 0) && p.get(2, 0) <= p.get(3, 0),
                "{tone_map:?} keeps order"
            );
        }
    }
}

#[test]
fn oversized_dimensions_are_refused() {
    // 40000×1 at 1 bit is a 5 KB file but wider than the limit.
    let wide = dither_color::Indexed::new(Plane::new(40_000, 1, 0), dither_color::Palette::named("1bit").unwrap());
    assert!(matches!(encode_png(&wide, 1), Err(Error::TooLarge { .. })));
    let mut png = Vec::new();
    {
        let mut encoder = ::png::Encoder::new(&mut png, 40_000, 1);
        encoder.set_depth(::png::BitDepth::One);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 5000]).unwrap();
    }
    assert!(decode(&png).is_err());
    // Scale that would overflow the limit.
    let small = indexed("1bit", 100, 100);
    assert!(matches!(encode_png(&small, 1000), Err(Error::TooLarge { .. })));
    // A BMP header claiming 100000×100000.
    let mut bmp = encode(Picture::Indexed(&small), Format::Bmp, &EncodeOptions::default())
        .unwrap()
        .bytes;
    bmp[18..22].copy_from_slice(&100_000i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&100_000i32.to_le_bytes());
    assert!(decode(&bmp).is_err());
    // A PSD header claiming 300000×300000.
    let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
    psd.extend_from_slice(&300_000u32.to_be_bytes());
    psd.extend_from_slice(&300_000u32.to_be_bytes());
    psd.extend_from_slice(&[0, 8, 0, 3]);
    assert!(matches!(decode_with(&psd, &on()), Err(Error::TooLarge { .. })));
    // An XBM claiming more than the limit.
    let xbm = b"#define a_width 99999\n#define a_height 2\nstatic char a_bits[] = { 0x00 };";
    assert!(matches!(decode_with(xbm, &on()), Err(Error::TooLarge { .. })));
}

/// Files of every format this crate writes, to cut and corrupt.
fn samples() -> Vec<(Format, Vec<u8>)> {
    let picture = indexed("pico-8", 23, 11);
    let mut out: Vec<(Format, Vec<u8>)> = Format::ALL
        .iter()
        .map(|&f| {
            (
                f,
                encode(Picture::Indexed(&picture), f, &EncodeOptions::default())
                    .unwrap()
                    .bytes,
            )
        })
        .collect();
    let frames: Vec<dither_io::Frame<'_>> = (0..3)
        .map(|_| dither_io::Frame::new(&picture, dither_graph::Rational::new(1, 10).unwrap()))
        .collect();
    for f in [Format::Gif, Format::Png, Format::Webp] {
        out.push((
            f,
            dither_io::encode_animation(&frames, f, &dither_io::AnimOptions::default())
                .unwrap()
                .bytes,
        ));
    }
    out
}

#[test]
fn truncated_files_fail_cleanly() {
    for (format, bytes) in samples() {
        for cut in [0, 1, 8, 20, bytes.len() / 3, bytes.len() / 2, bytes.len() - 9] {
            let part = &bytes[..cut.min(bytes.len())];
            // Some decoders fill a cut-off tail with zeros, as viewers do. What matters is that none
            // panics and none returns an image of another size.
            if let Ok(decoded) = decode_with(part, &on()) {
                assert_eq!(
                    (decoded.image.width(), decoded.image.height()),
                    (23, 11),
                    "{format:?} cut at {cut}"
                );
            }
            let _ = decode_frames(part, &on());
        }
    }
}

#[test]
fn corrupted_files_never_panic() {
    for (format, bytes) in samples() {
        for step in 0..64usize {
            let mut bad = bytes.clone();
            let at = (step * 7919 + 13) % bad.len();
            bad[at] ^= 0x5a;
            let at2 = (step * 104_729 + 3) % bad.len();
            bad[at2] = bad[at2].wrapping_add(0x81);
            let _ = decode_with(&bad, &on());
            let _ = decode_frames(&bad, &on());
            let _ = dither_io::palette_from_image(&bad);
        }
        let _ = format;
    }
    for garbage in [
        &b""[..],
        b"\0\0\0\0",
        b"GIF89a",
        b"\x89PNG\r\n\x1a\n",
        b"RIFF\0\0\0\0WEBP",
        b"8BPS",
        b"<svg",
    ] {
        assert!(decode_with(garbage, &on()).is_err());
    }
}

#[test]
fn images_in_srgb_encode_unchanged() {
    // An image already in sRGB (not linear) is written as it is.
    let plane = Plane::from_fn(4, 1, |x, _| x as f32 / 3.0);
    let srgb = Image::new(Layout::Gray, Transfer::Srgb, vec![plane]).unwrap();
    let png = encode(Picture::Image(&srgb), Format::Png, &EncodeOptions::default()).unwrap();
    let back = rgb_of(&decode(&png.bytes).unwrap().image);
    assert_eq!(back.iter().map(|c| c.r).collect::<Vec<_>>(), [0, 85, 170, 255]);
}
