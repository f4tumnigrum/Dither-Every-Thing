//! `cargo bench -p dither-algo-filter`. Resizing runs before every render whose pixel size is not 1;
//! the edge-preserving filters and edge tangent flow are the slowest preprocessing steps.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use dither_algo_filter::{
    Anisotropic, Etf, Filter, anisotropic_kuwahara, bilateral, etf, kuwahara, resample, resize, unsharp,
};
use dither_base::{CancelToken, Plane};

fn photo_like(width: u32, height: u32) -> Plane<f32> {
    Plane::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        (0.5 + 0.35 * (u * 7.0 + v * 3.0).sin() * (v * 5.0).cos() + 0.1 * ((x * 13 + y * 7) % 17) as f32 / 17.0)
            .clamp(0.0, 1.0)
    })
}

const PIXELS: u64 = 1920 * 1080;

fn resizing(c: &mut Criterion) {
    let mut group = c.benchmark_group("resize");
    let input = photo_like(1920, 1080);
    group.throughput(Throughput::Elements(PIXELS));
    for (w, h) in [(960, 540), (640, 360), (1440, 810), (3840, 2160)] {
        group.bench_function(BenchmarkId::from_parameter(format!("1920x1080-to-{w}x{h}")), |b| {
            b.iter(|| resize(&input, w, h));
        });
    }
    group.finish();
}

fn lanczos(c: &mut Criterion) {
    let mut group = c.benchmark_group("lanczos3");
    let input = photo_like(1920, 1080);
    group.throughput(Throughput::Elements(PIXELS));
    for (w, h) in [(1280, 720), (3840, 2160)] {
        group.bench_function(BenchmarkId::from_parameter(format!("1920x1080-to-{w}x{h}")), |b| {
            b.iter(|| resample(&input, w, h, Filter::Lanczos3));
        });
    }
    group.finish();
}

fn sharpening(c: &mut Criterion) {
    let mut group = c.benchmark_group("unsharp");
    let input = photo_like(1920, 1080);
    group.throughput(Throughput::Elements(PIXELS));
    group.bench_function("1920x1080", |b| {
        b.iter(|| {
            let mut plane = input.clone();
            unsharp(&mut plane, 1.0, 0.5);
            plane
        });
    });
    group.finish();
}

fn edge_preserving(c: &mut Criterion) {
    let mut group = c.benchmark_group("edge-preserving");
    group.sample_size(10);
    let input = photo_like(1920, 1080);
    let cancel = CancelToken::never();
    group.throughput(Throughput::Elements(PIXELS));
    group.bench_function("bilateral-gray-sigma3-1920x1080", |b| {
        b.iter(|| bilateral(&[&input], 3.0, 0.1, &cancel).unwrap());
    });
    group.bench_function("bilateral-rgb-sigma3-1920x1080", |b| {
        b.iter(|| bilateral(&[&input, &input, &input], 3.0, 0.1, &cancel).unwrap());
    });
    group.bench_function("kuwahara-rgb-r6-1920x1080", |b| {
        b.iter(|| kuwahara(&[&input, &input, &input], 6, &cancel).unwrap());
    });
    let settings = Anisotropic {
        radius: 4.0,
        ..Anisotropic::default()
    };
    group.bench_function("anisotropic-kuwahara-gray-r4-1920x1080", |b| {
        b.iter(|| anisotropic_kuwahara(&[&input], &settings, &cancel).unwrap());
    });
    group.bench_function("etf-r5x3-1920x1080", |b| {
        b.iter(|| etf(&input, &Etf::default(), &cancel).unwrap());
    });
    group.finish();
}

criterion_group!(benches, resizing, lanczos, sharpening, edge_preserving);
criterion_main!(benches);
