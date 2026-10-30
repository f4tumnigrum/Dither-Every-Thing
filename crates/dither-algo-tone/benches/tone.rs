//! `cargo bench -p dither-algo-tone`. CLAHE and curves at 1080p: the two tone stages that run on
//! every pixel with the most work per pixel.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use dither_algo_tone::{Clahe, Curve, Curves};
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};

fn photo_like(width: u32, height: u32) -> Image {
    let planes = [0.0f32, 1.3, 2.1]
        .map(|phase| {
            Plane::from_fn(width, height, |x, y| {
                let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
                let wave = 0.5 + 0.35 * (u * 7.0 + v * 3.0 + phase).sin() * (v * 5.0).cos();
                (wave + 0.1 * ((x * 13 + y * 7) % 17) as f32 / 17.0).clamp(0.0, 1.0) * 0.8
            })
        })
        .to_vec();
    Image::new(Layout::Rgb, Transfer::Linear, planes).expect("three planes")
}

fn clahe(c: &mut Criterion) {
    let image = photo_like(1920, 1080);
    let cancel = CancelToken::never();
    let mut group = c.benchmark_group("clahe");
    group.throughput(Throughput::Elements(1920 * 1080));
    group.bench_function("1920x1080-luminance-8x8", |b| {
        b.iter(|| Clahe::default().apply(&image, &cancel).expect("not cancelled"));
    });
    group.finish();
}

fn curves(c: &mut Criterion) {
    let image = photo_like(1920, 1080);
    let cancel = CancelToken::never();
    let s_curve = Curve::new(&[[0.0, 0.0], [0.25, 0.18], [0.75, 0.84], [1.0, 1.0]]);
    let mut group = c.benchmark_group("curves");
    group.throughput(Throughput::Elements(1920 * 1080));
    let master = Curves {
        master: s_curve.clone(),
        ..Curves::default()
    };
    group.bench_function("1920x1080-master", |b| {
        b.iter(|| master.apply(&image, &cancel).expect("not cancelled"));
    });
    let all = Curves {
        master: s_curve.clone(),
        red: Curve::new(&[[0.0, 0.05], [1.0, 0.95]]),
        luminance: s_curve,
        ..Curves::default()
    };
    group.bench_function("1920x1080-channels-and-luminance", |b| {
        b.iter(|| all.apply(&image, &cancel).expect("not cancelled"));
    });
    group.finish();
}

criterion_group!(benches, clahe, curves);
criterion_main!(benches);
