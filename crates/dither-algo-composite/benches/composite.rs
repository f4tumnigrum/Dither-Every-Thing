//! `cargo bench -p dither-algo-composite`: blending, shape masks, brush strokes and text at 1080p.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use dither_algo_composite::{
    Blend, BlendMode, Shape, Stroke, TextLayer, blend, parse_path, render_text, shape_mask, stroke_mask,
};
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};

const FONT: &[u8] = include_bytes!("../tests/fonts/SpaceMono-Regular-latin.ttf");
const W: u32 = 1920;
const H: u32 = 1080;

fn image(seed: u32) -> Image {
    let planes = (0..3)
        .map(|c| {
            Plane::from_fn(W, H, |x, y| {
                dither_base::hash::to_unit(dither_base::hash::coord(u64::from(seed + c), x, y, 0))
            })
        })
        .collect();
    Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
}

fn blends(c: &mut Criterion) {
    let (base, layer) = (image(0), image(10));
    let mask = Plane::from_fn(W, H, |x, _| x as f32 / W as f32);
    let never = CancelToken::never();
    let mut group = c.benchmark_group("blend");
    group.throughput(Throughput::Elements(u64::from(W * H)));
    for mode in [BlendMode::Normal, BlendMode::SoftLight, BlendMode::Color] {
        let how = Blend {
            mode,
            opacity: 0.8,
            clip: false,
        };
        group.bench_function(mode.name(), |b| {
            b.iter(|| blend(&base, &layer, Some(&mask), how, &never).unwrap());
        });
    }
    group.finish();
}

fn masks(c: &mut Criterion) {
    let never = CancelToken::never();
    let mut group = c.benchmark_group("mask");
    group.throughput(Throughput::Elements(u64::from(W * H)));
    let ellipse = Shape::Ellipse {
        center: [960.0, 540.0],
        radii: [700.0, 400.0],
        angle: 0.3,
    };
    group.bench_function("ellipse", |b| {
        b.iter(|| shape_mask(&ellipse, W, H, 0.0, &never).unwrap());
    });
    group.bench_function("ellipse-feathered", |b| {
        b.iter(|| shape_mask(&ellipse, W, H, 16.0, &never).unwrap());
    });
    let path = Shape::Polygon {
        contours: parse_path("M200 900 C200 100 1700 100 1700 900 S 900 1000 200 900 Z", 0.005).unwrap(),
        rule: dither_algo_composite::FillRule::NonZero,
    };
    group.bench_function("bezier", |b| b.iter(|| shape_mask(&path, W, H, 0.0, &never).unwrap()));
    let strokes: Vec<Stroke> = (0..20)
        .map(|i| Stroke {
            points: (0..50)
                .map(|j| {
                    [
                        j as f32 * 38.0,
                        100.0 + i as f32 * 45.0 + (j as f32 * 0.4).sin() * 30.0,
                        1.0,
                    ]
                })
                .collect(),
            width: 24.0,
            hardness: 0.6,
            ..Stroke::default()
        })
        .collect();
    group.bench_function("brush-20-strokes", |b| {
        b.iter(|| stroke_mask(&strokes, W, H, &never).unwrap());
    });
    group.finish();
}

fn text(c: &mut Criterion) {
    let never = CancelToken::never();
    let fonts = [FONT];
    let layer = TextLayer {
        text: "The quick brown fox jumps over the lazy dog. 0123456789",
        fonts: &fonts,
        size: 64.0,
        origin: [40.0, 40.0],
        wrap_width: Some(1800.0),
        ..TextLayer::default()
    };
    c.bench_function("text/64px-line", |b| {
        b.iter(|| render_text(&layer, W, H, &never).unwrap());
    });
}

criterion_group!(benches, blends, masks, text);
criterion_main!(benches);
