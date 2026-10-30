//! `cargo bench -p dither-algo-text`. The M3 target: fitting a 160×90-cell grid of sextants in
//! truecolour in 16 ms or less.

use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use dither_algo_text::{
    AtlasOptions, Charset, ColorMode, GlyphSet, Layout, Matcher, Options, Sampling, Search, build, convert,
};
use dither_base::{CancelToken, Image, Layout as Planes, Plane, Transfer};

/// Smooth colour gradients under seeded noise, so no cell is trivially flat.
fn photo_like(width: u32, height: u32) -> Image {
    let planes = (0..3u32)
        .map(|c| {
            Plane::from_fn(width, height, |x, y| {
                let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
                let noise = dither_base::hash::to_unit(dither_base::hash::coord(u64::from(c), x, y, 0));
                let wave = 0.5 + 0.35 * libm::sinf(u * (5.0 + c as f32) + v * 3.0) * libm::cosf(v * 4.0);
                (wave + 0.15 * (noise - 0.5)).clamp(0.0, 1.0)
            })
        })
        .collect();
    Image::new(Planes::Rgb, Transfer::Linear, planes).unwrap()
}

fn glyphs(charset: Charset, cell: (u32, u32)) -> GlyphSet {
    let options = AtlasOptions {
        charset,
        size: cell.0 as f32,
        cell: Some(cell),
        ..AtlasOptions::default()
    };
    GlyphSet::new(Arc::new(build(None, &options).unwrap()))
}

fn sextants(c: &mut Criterion) {
    let set = glyphs(Charset::Sextants, (8, 12));
    let image = photo_like(160 * 8, 90 * 12);
    let options = Options {
        layout: Layout::Columns(160),
        color: ColorMode::default(),
        ..Options::default()
    };
    let grid = convert(&image, &set, &options, Default::default(), &CancelToken::never()).unwrap();
    assert_eq!((grid.cols, grid.rows), (160, 90));
    c.bench_function("fit/sextants/truecolor/160x90", |b| {
        b.iter(|| convert(&image, &set, &options, Default::default(), &CancelToken::never()).unwrap());
    });
    // The same grid from an image already at the sample resolution: the fit alone.
    let small = photo_like(320, 270);
    c.bench_function("fit/sextants/truecolor/160x90/fit-only", |b| {
        b.iter(|| convert(&small, &set, &options, Default::default(), &CancelToken::never()).unwrap());
    });
}

fn others(c: &mut Criterion) {
    let image = photo_like(1280, 1080);
    let octants = glyphs(Charset::Octants, (8, 16));
    let options = Options {
        layout: Layout::Columns(160),
        ..Options::default()
    };
    c.bench_function("fit/octants/truecolor/160x68", |b| {
        b.iter(|| convert(&image, &octants, &options, Default::default(), &CancelToken::never()).unwrap());
    });
    let ascii = glyphs(Charset::Ascii, (8, 16));
    for (name, matcher) in [
        ("luminance", Matcher::Luminance),
        ("structure", Matcher::Structure { search: Search::Exact }),
        ("fit", Matcher::Fit),
    ] {
        let options = Options {
            matcher,
            layout: Layout::Columns(160),
            sampling: Sampling::Grid(4, 8),
            ..Options::default()
        };
        c.bench_function(&format!("ascii/{name}/160x68"), |b| {
            b.iter(|| convert(&image, &ascii, &options, Default::default(), &CancelToken::never()).unwrap());
        });
    }
}

criterion_group!(benches, sextants, others);
criterion_main!(benches);
