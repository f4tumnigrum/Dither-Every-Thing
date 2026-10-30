//! GIF, APNG and WebP animations: frame counts, delays, loops, palettes and frame differences.

mod common;

use common::{colors_of, image, indexed, rgb_of, rgba_of};
use dither_base::{Layout, Plane};
use dither_color::{Indexed, Palette, Rgb8};
use dither_graph::Rational;
use dither_io::{
    AnimOptions, DecodeOptions, EncodeOptions, Format, Frame, GifPalette, Picture, Warning, decode_frames, encode,
    encode_animation, is_animated,
};

fn r(n: i64, d: i64) -> Rational {
    Rational::new(n, d).unwrap()
}

/// A moving dot on a background: frames differ in a small area.
fn dot_frames(palette: &str, count: u32) -> Vec<Indexed> {
    let palette = Palette::named(palette).unwrap();
    (0..count)
        .map(|i| {
            Indexed::new(
                Plane::from_fn(12, 8, |x, y| u8::from(x == 2 + i && y == 3) * (1 + i as u8 % 3)),
                palette.clone(),
            )
        })
        .collect()
}

fn frames<'a>(pictures: &'a [Indexed], delays: &[Rational]) -> Vec<Frame<'a>> {
    pictures.iter().zip(delays).map(|(p, d)| Frame::new(p, *d)).collect()
}

fn check(format: Format, options: &AnimOptions, delays: &[Rational], loops: u16) {
    let pictures = dot_frames("gameboy", delays.len() as u32);
    let encoded = encode_animation(&frames(&pictures, delays), format, options).unwrap();
    let animation = decode_frames(&encoded.bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(animation.frames.len(), pictures.len(), "{format:?}");
    assert_eq!(animation.loops, loops, "{format:?}");
    for ((frame, picture), delay) in animation.frames.iter().zip(&pictures).zip(delays) {
        assert_eq!(frame.delay, *delay, "{format:?}");
        assert_eq!(rgb_of(&frame.image), colors_of(picture), "{format:?}");
    }
}

#[test]
fn frame_counts_delays_and_loops_survive() {
    let delays = [r(1, 10), r(1, 5), r(1, 2), r(3, 100)];
    for format in [Format::Gif, Format::Png, Format::Webp] {
        for optimize in [false, true] {
            for loops in [0, 1, 3] {
                let options = AnimOptions {
                    loops,
                    optimize,
                    ..AnimOptions::default()
                };
                check(format, &options, &delays, loops);
            }
        }
    }
}

#[test]
fn repeated_frames_merge_and_rects_shrink() {
    let pictures = dot_frames("gameboy", 2);
    let sequence = [&pictures[0], &pictures[0], &pictures[0], &pictures[1]];
    let frames: Vec<Frame<'_>> = sequence.iter().map(|p| Frame::new(*p, r(1, 10))).collect();
    for format in [Format::Gif, Format::Png, Format::Webp] {
        let plain = encode_animation(
            &frames,
            format,
            &AnimOptions {
                optimize: false,
                ..AnimOptions::default()
            },
        )
        .unwrap();
        let optimized = encode_animation(&frames, format, &AnimOptions::default()).unwrap();
        assert!(optimized.bytes.len() < plain.bytes.len(), "{format:?}");
        let animation = decode_frames(&optimized.bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(animation.frames.len(), 2, "{format:?}");
        assert_eq!(animation.frames[0].delay, r(3, 10), "{format:?}");
        assert_eq!(animation.duration(), r(4, 10));
        assert_eq!(
            rgb_of(&animation.frames[1].image),
            colors_of(&pictures[1]),
            "{format:?}"
        );
    }
}

#[test]
fn animations_tell_themselves_from_stills() {
    let pictures = dot_frames("gameboy", 3);
    let delays = [r(1, 10); 3];
    for format in [Format::Gif, Format::Png, Format::Webp] {
        let moving = encode_animation(&frames(&pictures, &delays), format, &AnimOptions::default()).unwrap();
        assert!(is_animated(&moving.bytes), "{format:?}");
        let still = encode(Picture::Indexed(&pictures[0]), format, &EncodeOptions::default()).unwrap();
        assert!(!is_animated(&still.bytes), "{format:?}");
    }
    assert!(!is_animated(b"not an image"));
}

#[test]
fn delays_round_to_what_formats_store() {
    let pictures = dot_frames("gameboy", 2);
    let delays = [r(1, 30), r(1, 30)];
    let gif = encode_animation(&frames(&pictures, &delays), Format::Gif, &AnimOptions::default()).unwrap();
    assert!(gif.warnings.contains(&Warning::DelayRounded));
    let back = decode_frames(&gif.bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.frames[0].delay, r(3, 100));
    let apng = encode_animation(&frames(&pictures, &delays), Format::Png, &AnimOptions::default()).unwrap();
    assert!(apng.warnings.is_empty());
    let back = decode_frames(&apng.bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(back.frames[0].delay, r(1, 30));
}

#[test]
fn gif_palettes_are_global_or_per_frame() {
    // Two frames with 200 different colors each: together more than 256.
    let palette =
        |offset: u32| Palette::new((0..200).map(|i| Rgb8::from_u32((i + offset) * 0x010307)).collect()).unwrap();
    let pictures = [
        Indexed::new(Plane::from_fn(20, 10, |x, y| (x + y * 20) as u8), palette(0)),
        Indexed::new(Plane::from_fn(20, 10, |x, y| (x + y * 20) as u8), palette(500)),
    ];
    let delays = [r(1, 10), r(1, 10)];
    let frames = frames(&pictures, &delays);
    let global = AnimOptions {
        palette: GifPalette::Global,
        ..AnimOptions::default()
    };
    assert!(encode_animation(&frames, Format::Gif, &global).is_err());
    for palette in [GifPalette::Auto, GifPalette::PerFrame] {
        let gif = encode_animation(
            &frames,
            Format::Gif,
            &AnimOptions {
                palette,
                ..AnimOptions::default()
            },
        )
        .unwrap();
        let back = decode_frames(&gif.bytes, &DecodeOptions::default()).unwrap();
        for (frame, picture) in back.frames.iter().zip(&pictures) {
            assert_eq!(rgb_of(&frame.image), colors_of(picture), "{palette:?}");
        }
    }
    // Frames sharing colors fit one global table.
    let small = dot_frames("pico-8", 3);
    let gif = encode_animation(&frames_of(&small), Format::Gif, &global).unwrap();
    assert_eq!(gif.bytes[10] & 0x80, 0x80, "global color table flag");
    // APNG has one palette: frames whose colors do not fit go true color, still exact.
    let apng = encode_animation(&frames, Format::Png, &AnimOptions::default()).unwrap();
    assert_eq!(apng.warnings, [Warning::Truecolor]);
    let back = decode_frames(&apng.bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(rgb_of(&back.frames[1].image), colors_of(&pictures[1]));
}

fn frames_of(pictures: &[Indexed]) -> Vec<Frame<'_>> {
    pictures.iter().map(|p| Frame::new(p, r(1, 10))).collect()
}

#[test]
fn transparency_survives_animation() {
    let pictures = dot_frames("gameboy", 3);
    let options = AnimOptions {
        transparent: Some(0),
        ..AnimOptions::default()
    };
    for format in [Format::Gif, Format::Png, Format::Webp] {
        let encoded = encode_animation(&frames_of(&pictures), format, &options).unwrap();
        let back = decode_frames(&encoded.bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(back.frames.len(), 3, "{format:?}");
        for (frame, picture) in back.frames.iter().zip(&pictures) {
            let px = rgba_of(&frame.image);
            for (i, &index) in picture.indices().as_slice().iter().enumerate() {
                assert_eq!(px[i][3] == 0, index == 0, "{format:?} pixel {i}");
            }
        }
    }
}

#[test]
fn images_animate_too() {
    let a = image(Layout::Rgba, 9, 9);
    let b = image(Layout::Rgb, 9, 9);
    let frames = [Frame::new(&a, r(1, 4)), Frame::new(&b, r(1, 4))];
    for format in [Format::Png, Format::Webp] {
        let encoded = encode_animation(&frames, format, &AnimOptions::default()).unwrap();
        let back = decode_frames(&encoded.bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(rgba_of(&back.frames[0].image), rgba_of(&a), "{format:?}");
        assert_eq!(rgb_of(&back.frames[1].image), rgb_of(&b), "{format:?}");
    }
    let narrow = image(Layout::Rgb, 8, 9);
    let odd = [Frame::new(&a, r(1, 4)), Frame::new(&narrow, r(1, 4))];
    assert!(encode_animation(&odd, Format::Png, &AnimOptions::default()).is_err());
    assert!(encode_animation(&[], Format::Gif, &AnimOptions::default()).is_err());
    assert!(encode_animation(&frames, Format::Bmp, &AnimOptions::default()).is_err());
    let one = indexed("1bit", 3, 3);
    let still = decode_frames(
        &encode(Picture::Indexed(&one), Format::Png, &EncodeOptions::default())
            .unwrap()
            .bytes,
        &DecodeOptions::default(),
    )
    .unwrap();
    assert_eq!(still.frames.len(), 1);
}

#[test]
fn huge_animated_canvases_are_refused() {
    // An animated WebP whose VP8X header claims a 16777216×16777216 canvas.
    let pictures = dot_frames("gameboy", 2);
    let mut webp = encode_animation(&frames_of(&pictures), Format::Webp, &AnimOptions::default())
        .unwrap()
        .bytes;
    let vp8x = webp.windows(4).position(|w| w == b"VP8X").unwrap();
    webp[vp8x + 12..vp8x + 18].fill(0xff);
    assert!(decode_frames(&webp, &DecodeOptions::default()).is_err());
    // A GIF whose screen is 65535×65535.
    let mut gif = encode_animation(&frames_of(&pictures), Format::Gif, &AnimOptions::default())
        .unwrap()
        .bytes;
    gif[6..10].fill(0xff);
    assert!(decode_frames(&gif, &DecodeOptions::default()).is_err());
}
