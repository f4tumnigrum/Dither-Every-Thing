//! Every encoder: encode, decode back, compare exactly (or within JPEG's precision).

mod common;

use common::{codes16, colors_of, image, image16, indexed, rgb_of, rgba_of};
use dither_base::{Bitmap1, Layout, Plane};
use dither_color::{Indexed, Palette, Rgb8};
use dither_io::{
    EncodeOptions, Format, Picture, Plate, PnmKind, TiffCompression, Warning, decode, decode_xbm, encode, encode_bmp,
    encode_ico, encode_jpeg_thumbnail, encode_png_with, encode_pnm, encode_qoi, encode_tga, encode_tiff,
    encode_tiff_plates, encode_webp, encode_xbm,
};

fn opts() -> EncodeOptions {
    EncodeOptions::default()
}

fn decoded_colors(bytes: &[u8]) -> Vec<Rgb8> {
    rgb_of(&decode(bytes).unwrap().image)
}

fn check_indexed(bytes: &[u8], picture: &Indexed, format: &str) {
    let decoded = decode(bytes).unwrap();
    assert_eq!(decoded.format, format);
    assert_eq!(
        (decoded.image.width(), decoded.image.height()),
        (picture.width(), picture.height())
    );
    assert_eq!(rgb_of(&decoded.image), colors_of(picture), "{format}");
}

#[test]
fn every_format_round_trips_an_indexed_result() {
    let two = indexed("1bit", 13, 5);
    let four = indexed("gameboy", 13, 5);
    let sixteen = indexed("pico-8", 13, 5);
    for format in Format::ALL {
        let pictures: &[&Indexed] = match format {
            Format::Pbm | Format::Xbm => &[&two],
            Format::Pgm => &[&two],
            Format::Jpeg => &[],
            _ => &[&two, &four, &sixteen],
        };
        for picture in pictures {
            let encoded = encode(Picture::Indexed(picture), format, &opts()).unwrap();
            assert!(encoded.warnings.is_empty(), "{format:?}: {:?}", encoded.warnings);
            let decoded = dither_io::decode_with(&encoded.bytes, &dither_io::DecodeOptions::default()).unwrap();
            assert_eq!(rgb_of(&decoded.image), colors_of(picture), "{format:?}");
        }
    }
    let jpeg = encode(Picture::Indexed(&sixteen), Format::Jpeg, &opts()).unwrap();
    assert!(jpeg.warnings.contains(&Warning::LossyJpeg));
}

#[test]
fn png_writes_every_sample_layout() {
    for layout in [Layout::Gray, Layout::GrayAlpha, Layout::Rgb, Layout::Rgba] {
        let picture = image(layout, 9, 7);
        let png = encode_png_with((&picture).into(), &opts()).unwrap();
        let decoded = decode(&png.bytes).unwrap();
        assert_eq!(decoded.bits, 8);
        assert_eq!(decoded.image.layout(), layout);
        assert_eq!(rgba_of(&decoded.image), rgba_of(&picture), "{layout:?}");

        let (deep, codes) = image16(layout, 9, 7);
        let png = encode_png_with(
            (&deep).into(),
            &EncodeOptions {
                sixteen: true,
                ..opts()
            },
        )
        .unwrap();
        let decoded = decode(&png.bytes).unwrap();
        assert_eq!(decoded.bits, 16);
        assert_eq!(codes16(&decoded.image), codes, "{layout:?} at 16 bits");
    }
}

#[test]
fn png_keeps_bitmaps_and_transparency() {
    let bits = Bitmap1::from_plane(&Plane::from_fn(11, 4, |x, y| u8::from((x + y) % 3 == 0)));
    let colors = [Rgb8::new(10, 20, 30), Rgb8::new(250, 240, 230)];
    let png = encode_png_with(Picture::Bitmap(&bits, colors), &opts()).unwrap();
    let got = decoded_colors(&png.bytes);
    for (i, c) in got.iter().enumerate() {
        let on = bits.get(i as u32 % 11, i as u32 / 11);
        assert_eq!(*c, colors[usize::from(on)]);
    }
    let picture = indexed("gameboy", 6, 2);
    let png = encode_png_with(
        Picture::Indexed(&picture),
        &EncodeOptions {
            transparent: Some(2),
            ..opts()
        },
    )
    .unwrap();
    let decoded = decode(&png.bytes).unwrap().image;
    for (i, px) in rgba_of(&decoded).iter().enumerate() {
        let index = picture.indices().as_slice()[i];
        assert_eq!(px[3] == 0, index == 2);
    }
    // Scaling enlarges each pixel into a block.
    let big = encode_png_with(Picture::Indexed(&picture), &EncodeOptions::scaled(3)).unwrap();
    let decoded = decode(&big.bytes).unwrap().image;
    assert_eq!((decoded.width(), decoded.height()), (18, 6));
    assert_eq!(rgb_of(&decoded)[18 * 4 + 7], colors_of(&picture)[6 + 2]);
}

#[cfg(feature = "oxipng")]
#[test]
fn oxipng_shrinks_without_changing_pixels() {
    let picture = indexed("pico-8", 64, 64);
    let plain = encode_png_with(Picture::Indexed(&picture), &opts()).unwrap();
    let small = encode_png_with(
        Picture::Indexed(&picture),
        &EncodeOptions {
            optimize: true,
            ..opts()
        },
    )
    .unwrap();
    assert!(small.bytes.len() <= plain.bytes.len());
    assert_eq!(decoded_colors(&small.bytes), colors_of(&picture));
}

#[cfg(not(feature = "oxipng"))]
#[test]
fn optimising_without_oxipng_warns() {
    let picture = indexed("1bit", 4, 4);
    let png = encode_png_with(
        Picture::Indexed(&picture),
        &EncodeOptions {
            optimize: true,
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(png.warnings, [Warning::NotOptimized]);
}

#[test]
fn webp_is_lossless() {
    for layout in [Layout::Gray, Layout::Rgb, Layout::Rgba] {
        let picture = image(layout, 17, 9);
        let webp = encode_webp((&picture).into(), &opts()).unwrap();
        let decoded = decode(&webp.bytes).unwrap();
        assert_eq!(decoded.format, "webp");
        assert_eq!(rgba_of(&decoded.image), rgba_of(&picture), "{layout:?}");
    }
    let picture = indexed("pico-8", 9, 9);
    check_indexed(
        &encode_webp(Picture::Indexed(&picture), &opts()).unwrap().bytes,
        &picture,
        "webp",
    );
}

#[test]
fn tiff_writes_bilevel_gray_rgb_and_cmyk() {
    for compression in [TiffCompression::None, TiffCompression::Lzw, TiffCompression::Deflate] {
        let options = EncodeOptions {
            tiff_compression: compression,
            dpi: Some(300.0),
            ..opts()
        };
        let bits = Bitmap1::from_plane(&Plane::from_fn(21, 6, |x, y| u8::from((x * y) % 5 == 1)));
        let tiff = encode_tiff((&bits).into(), &options).unwrap();
        let mut reader = tiff::decoder::Decoder::new(std::io::Cursor::new(&tiff.bytes)).unwrap();
        assert_eq!(reader.colortype().unwrap(), tiff::ColorType::Gray(1), "1-bit");
        let got = decoded_colors(&tiff.bytes);
        for (i, c) in got.iter().enumerate() {
            let on = bits.get(i as u32 % 21, i as u32 / 21);
            assert_eq!(*c, if on { Rgb8::WHITE } else { Rgb8::BLACK }, "{compression:?}");
        }
        for layout in [Layout::Gray, Layout::GrayAlpha, Layout::Rgb, Layout::Rgba] {
            let picture = image(layout, 33, 5);
            let tiff = encode_tiff((&picture).into(), &options).unwrap();
            let decoded = decode(&tiff.bytes).unwrap();
            assert_eq!(decoded.format, "tiff");
            assert_eq!(rgba_of(&decoded.image), rgba_of(&picture), "{layout:?} {compression:?}");
            let (deep, codes) = image16(layout, 33, 5);
            let tiff = encode_tiff(
                (&deep).into(),
                &EncodeOptions {
                    sixteen: true,
                    ..options
                },
            )
            .unwrap();
            // Gray with alpha is written as RGBA, which more readers take.
            let expected = match layout {
                Layout::GrayAlpha => vec![codes[0].clone(), codes[0].clone(), codes[0].clone(), codes[1].clone()],
                _ => codes,
            };
            assert_eq!(codes16(&decode(&tiff.bytes).unwrap().image), expected, "{layout:?} 16");
        }
        let picture = image(Layout::Rgb, 8, 8);
        let cmyk = encode_tiff((&picture).into(), &EncodeOptions { cmyk: true, ..options }).unwrap();
        let mut reader = tiff::decoder::Decoder::new(std::io::Cursor::new(&cmyk.bytes)).unwrap();
        assert_eq!(reader.colortype().unwrap(), tiff::ColorType::CMYK(8));
        for (a, b) in rgb_of(&decode(&cmyk.bytes).unwrap().image).iter().zip(rgb_of(&picture)) {
            let close = |x: u8, y: u8| x.abs_diff(y) <= 1;
            assert!(close(a.r, b.r) && close(a.g, b.g) && close(a.b, b.b), "{a} {b}");
        }
    }
}

#[test]
fn tiff_separations_are_pages_or_cmyk() {
    let (w, h) = (16, 4);
    let screened = Bitmap1::from_plane(&Plane::from_fn(w, h, |x, _| u8::from(x % 2 == 0)));
    let coverage: Vec<Plane<u8>> = (0..4)
        .map(|k| Plane::from_fn(w, h, |x, y| (x * 16 + y + k * 3) as u8))
        .collect();
    let plates = [
        Plate::Bits {
            name: "Black",
            bits: &screened,
        },
        Plate::Coverage {
            name: "PANTONE 185 C",
            coverage: &coverage[0],
        },
    ];
    let tiff = encode_tiff_plates(&plates, false, &opts()).unwrap();
    let mut reader = tiff::decoder::Decoder::new(std::io::Cursor::new(&tiff.bytes)).unwrap();
    assert_eq!(reader.colortype().unwrap(), tiff::ColorType::Gray(1));
    let page_name = |r: &mut tiff::decoder::Decoder<_>| r.get_tag_ascii_string(tiff::tags::Tag::Unknown(285)).unwrap();
    assert_eq!(page_name(&mut reader), "Black");
    reader.next_image().unwrap();
    assert_eq!(page_name(&mut reader), "PANTONE 185 C");
    let tiff::decoder::DecodingResult::U8(ink) = reader.read_image().unwrap() else {
        panic!("8-bit")
    };
    // WhiteIsZero: decoders hand back the inverted value, so ink is dark.
    assert_eq!(ink.len(), (w * h) as usize);
    assert!(ink.iter().zip(coverage[0].as_slice()).all(|(a, b)| *a == 255 - b));
    assert!(!reader.more_images());

    let cmyk: Vec<Plate<'_>> = ["Cyan", "Magenta", "Yellow", "Black"]
        .iter()
        .zip(&coverage)
        .map(|(name, coverage)| Plate::Coverage { name, coverage })
        .collect();
    let tiff = encode_tiff_plates(&cmyk, true, &opts()).unwrap();
    let mut reader = tiff::decoder::Decoder::new(std::io::Cursor::new(&tiff.bytes)).unwrap();
    assert_eq!(reader.colortype().unwrap(), tiff::ColorType::CMYK(8));
    let tiff::decoder::DecodingResult::U8(data) = reader.read_image().unwrap() else {
        panic!("8-bit")
    };
    assert_eq!(&data[..4], &[0, 3, 6, 9]);
    assert!(encode_tiff_plates(&cmyk[..3], true, &opts()).is_err());
}

#[test]
fn bmp_writes_every_depth() {
    for palette in ["1bit", "gameboy", "pico-8", "websafe"] {
        let picture = indexed(palette, 13, 6);
        let bmp = encode_bmp(Picture::Indexed(&picture), &opts()).unwrap();
        let bits = u16::from_le_bytes([bmp.bytes[28], bmp.bytes[29]]);
        assert_eq!(
            bits,
            [1, 4, 4, 8][["1bit", "gameboy", "pico-8", "websafe"]
                .iter()
                .position(|p| *p == palette)
                .unwrap()]
        );
        check_indexed(&bmp.bytes, &picture, "bmp");
    }
    let picture = image(Layout::Rgb, 7, 3);
    let bmp = encode_bmp((&picture).into(), &EncodeOptions::scaled(2)).unwrap();
    assert_eq!(u16::from_le_bytes([bmp.bytes[28], bmp.bytes[29]]), 24);
    let decoded = decode(&bmp.bytes).unwrap().image;
    assert_eq!((decoded.width(), decoded.height()), (14, 6));
    assert_eq!(rgb_of(&decoded)[14 * 2 + 4], rgb_of(&picture)[7 + 2]);
    let rgba = image(Layout::Rgba, 2, 2);
    assert_eq!(
        encode_bmp((&rgba).into(), &opts()).unwrap().warnings,
        [Warning::AlphaDropped]
    );
}

#[test]
fn netpbm_writes_bits_gray_and_color() {
    let two = indexed("1bit", 10, 3);
    let pbm = encode_pnm(Picture::Indexed(&two), PnmKind::Auto, &opts()).unwrap();
    assert!(pbm.bytes.starts_with(b"P4\n10 3\n"));
    check_indexed(&pbm.bytes, &two, "pbm");
    let gray = image(Layout::Gray, 5, 4);
    let pgm = encode_pnm((&gray).into(), PnmKind::Auto, &opts()).unwrap();
    assert!(pgm.bytes.starts_with(b"P5\n"));
    assert_eq!(rgb_of(&decode(&pgm.bytes).unwrap().image), rgb_of(&gray));
    let color = image(Layout::Rgb, 5, 4);
    let ppm = encode_pnm((&color).into(), PnmKind::Ppm, &opts()).unwrap();
    assert!(ppm.bytes.starts_with(b"P6\n"));
    assert_eq!(rgb_of(&decode(&ppm.bytes).unwrap().image), rgb_of(&color));
    for layout in [Layout::Gray, Layout::Rgb] {
        let (deep, codes) = image16(layout, 6, 2);
        let kind = if layout == Layout::Gray {
            PnmKind::Pgm
        } else {
            PnmKind::Ppm
        };
        let file = encode_pnm(
            (&deep).into(),
            kind,
            &EncodeOptions {
                sixteen: true,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(codes16(&decode(&file.bytes).unwrap().image), codes);
    }
    // Colors in a 1-bit format become ink and paper.
    let colored = indexed("gameboy", 4, 1);
    let pbm = encode_pnm(Picture::Indexed(&colored), PnmKind::Pbm, &opts()).unwrap();
    assert_eq!(pbm.warnings, [Warning::ColorsReplaced]);
}

#[test]
fn xbm_round_trips() {
    let bits = Bitmap1::from_plane(&Plane::from_fn(19, 3, |x, y| u8::from((x ^ y) % 4 == 0)));
    // Ink is the darker color: black where bits are off.
    let xbm = encode_xbm((&bits).into(), "my-icon", &opts()).unwrap();
    let text = String::from_utf8(xbm.bytes.clone()).unwrap();
    assert!(text.starts_with("#define my_icon_width 19\n#define my_icon_height 3\n"));
    let back = decode_xbm(&xbm.bytes).unwrap();
    assert_eq!(back.to_plane(), bits.to_plane().map(|v| 1 - v));
    let decoded = dither_io::decode_with(&xbm.bytes, &dither_io::DecodeOptions::default()).unwrap();
    assert_eq!(decoded.format, "xbm");
}

#[test]
fn qoi_tga_and_ico_round_trip() {
    for layout in [Layout::Rgb, Layout::Rgba] {
        let picture = image(layout, 12, 5);
        let qoi = encode_qoi((&picture).into(), &opts()).unwrap();
        assert_eq!(
            rgba_of(&decode(&qoi.bytes).unwrap().image),
            rgba_of(&picture),
            "qoi {layout:?}"
        );
    }
    for layout in [Layout::Gray, Layout::Rgb, Layout::Rgba] {
        let picture = image(layout, 12, 5);
        let tga = encode_tga((&picture).into(), &opts()).unwrap();
        assert_eq!(
            rgba_of(&decode(&tga.bytes).unwrap().image),
            rgba_of(&picture),
            "tga {layout:?}"
        );
    }
    let picture = image(Layout::Rgba, 32, 32);
    let ico = encode_ico((&picture).into(), &opts()).unwrap();
    let decoded = decode(&ico.bytes).unwrap();
    assert_eq!(decoded.format, "ico");
    assert_eq!(rgba_of(&decoded.image), rgba_of(&picture));
    assert!(encode_ico((&picture).into(), &EncodeOptions::scaled(9)).is_err());
}

#[test]
fn jpeg_is_for_thumbnails_and_says_so() {
    let flat = Indexed::new(
        Plane::new(40, 30, 0),
        Palette::new(vec![Rgb8::new(200, 120, 40)]).unwrap(),
    );
    let jpeg = encode_jpeg_thumbnail(Picture::Indexed(&flat), 16, &opts()).unwrap();
    assert_eq!(jpeg.warnings, [Warning::LossyJpeg]);
    let decoded = decode(&jpeg.bytes).unwrap();
    assert_eq!((decoded.image.width(), decoded.image.height()), (16, 12));
    for c in rgb_of(&decoded.image) {
        assert!(
            c.r.abs_diff(200) <= 3 && c.g.abs_diff(120) <= 3 && c.b.abs_diff(40) <= 3,
            "{c}"
        );
    }
    // A dithered checkerboard comes back as its average tone, not as noise.
    let checker = Indexed::new(
        Plane::from_fn(64, 64, |x, y| ((x + y) % 2) as u8),
        Palette::named("1bit").unwrap(),
    );
    let thumb = dither_io::thumbnail(Picture::Indexed(&checker), 8).unwrap();
    assert_eq!((thumb.width(), thumb.height()), (8, 8));
    assert!(thumb.planes()[0].as_slice().iter().all(|v| (v - 0.5).abs() < 1e-6));
}

#[test]
fn gif_stills_hold_images_with_few_colors() {
    let picture = image(Layout::Rgb, 6, 6);
    let gif = encode(Picture::Image(&picture), Format::Gif, &opts()).unwrap();
    assert_eq!(decoded_colors(&gif.bytes), rgb_of(&picture));
    let (many, _) = image16(Layout::Rgb, 64, 64);
    assert!(matches!(
        encode(Picture::Image(&many), Format::Gif, &opts()),
        Err(dither_io::Error::TooManyColors(_))
    ));
}

#[cfg(feature = "native")]
#[test]
fn sequences_write_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let pattern = dither_io::SequencePattern::parse("frame_%04d.png").unwrap();
    let frames: Vec<Indexed> = (0..3)
        .map(|i| indexed(["1bit", "gameboy", "pico-8"][i], 5, 4))
        .collect();
    let pictures: Vec<Picture<'_>> = frames.iter().map(Picture::Indexed).collect();
    let (paths, warnings) =
        dither_io::write_sequence(dir.path(), &pattern, 9, &pictures, Format::Png, &opts()).unwrap();
    assert!(warnings.is_empty());
    assert!(paths[1].ends_with("frame_0010.png"));
    std::fs::write(dir.path().join("frame_10.png"), b"not part of it").unwrap();
    let read = dither_io::read_sequence(dir.path(), &pattern, &dither_io::DecodeOptions::default()).unwrap();
    assert_eq!(read.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [9, 10, 11]);
    for ((_, decoded), frame) in read.iter().zip(&frames) {
        assert_eq!(rgb_of(&decoded.image), colors_of(frame));
    }
}
