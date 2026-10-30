//! `cargo bench -p dither-algo-analysis`: perceptual error and scopes at 1080p.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use dither_algo_analysis::{Channel, Csf, CsfModel, histogram, perceptual_error, vectorscope, waveform};
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};

const W: u32 = 1920;
const H: u32 = 1080;

fn gray(seed: u64, amount: f32) -> Image {
    let plane = Plane::from_fn(W, H, |x, y| {
        let noise = dither_base::hash::to_unit(dither_base::hash::coord(seed, x, y, 0)) - 0.5;
        (x as f32 / W as f32 + amount * noise).clamp(0.0, 1.0)
    });
    Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap()
}

fn error(c: &mut Criterion) {
    let (a, b) = (gray(1, 0.0), gray(2, 0.5));
    let never = CancelToken::never();
    let mut group = c.benchmark_group("perceptual-error");
    group.throughput(Throughput::Elements(u64::from(W * H)));
    group.sample_size(10);
    for (name, model) in [("nasanen", CsfModel::Nasanen), ("gaussian", CsfModel::Gaussian)] {
        let csf = Csf {
            model,
            ..Csf::default()
        };
        group.bench_function(name, |bench| {
            bench.iter(|| perceptual_error(&a, &b, &csf, false, &never).unwrap());
        });
    }
    group.finish();
}

fn scopes(c: &mut Criterion) {
    let image = gray(3, 0.3);
    let never = CancelToken::never();
    let mut group = c.benchmark_group("scopes");
    group.throughput(Throughput::Elements(u64::from(W * H)));
    group.bench_function("histogram", |b| {
        b.iter(|| histogram(&image, &[Channel::Luminance], 256, &never).unwrap());
    });
    group.bench_function("waveform", |b| {
        b.iter(|| waveform(&image, 512, 256, false, 1.0, &never).unwrap());
    });
    group.bench_function("vectorscope", |b| {
        b.iter(|| vectorscope(&image, 256, 1.0, &never).unwrap());
    });
    group.finish();
}

criterion_group!(benches, error, scopes);
criterion_main!(benches);
