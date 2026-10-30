//! `cargo bench -p dither-color`: nearest-color search per metric at 16, 64 and 256 colors, the
//! plain scan against the grid [`Matcher::new`] uses above 32 colors.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use dither_base::hash::{coord, to_unit};
use dither_color::{Matcher, Metric, Nearest, Palette, Rgb8, Space};

const QUERIES: u32 = 4096;

/// `n` colors spread by the coordinate hash, so no palette's structure flatters a search.
fn palette(n: u32) -> Palette {
    let colors = (0..n)
        .map(|i| {
            let channel = |k: u32| (to_unit(coord(7, i, k, 0)) * 256.0) as u8;
            Rgb8::new(channel(0), channel(1), channel(2))
        })
        .collect();
    Palette::new(colors).unwrap()
}

/// Linear-light colors spread over the cube.
fn queries() -> Vec<[f32; 3]> {
    (0..QUERIES)
        .map(|i| [0, 1, 2].map(|k| to_unit(coord(11, i, k, 0))))
        .collect()
}

fn search(c: &mut Criterion) {
    let queries = queries();
    let mut group = c.benchmark_group("nearest");
    group.throughput(Throughput::Elements(u64::from(QUERIES)));
    for n in [16u32, 64, 256] {
        let palette = palette(n);
        let simd = Nearest::new(&palette, Space::Oklab);
        let coords: Vec<[f32; 3]> = queries.iter().map(|&q| Space::Oklab.color(q)).collect();
        group.bench_function(BenchmarkId::new("simd-oklab", n), |b| {
            b.iter(|| coords.iter().map(|&q| simd.find(q)).sum::<usize>());
        });
        for metric in Metric::ALL {
            let coords: Vec<[f32; 3]> = queries.iter().map(|&q| metric.coords(q)).collect();
            let plain = Matcher::scan(&palette, metric);
            group.bench_function(BenchmarkId::new(format!("plain-{}", metric.name()), n), |b| {
                b.iter(|| coords.iter().map(|&q| plain.find_plain(black_box(q))).sum::<usize>());
            });
            let fast = Matcher::new(&palette, metric);
            // Fill the grid's cells first, as a frame after the first would find them.
            black_box(coords.iter().map(|&q| fast.find(q)).sum::<usize>());
            group.bench_function(BenchmarkId::new(format!("matcher-{}", metric.name()), n), |b| {
                b.iter(|| coords.iter().map(|&q| fast.find(black_box(q))).sum::<usize>());
            });
        }
    }
    group.finish();
}

criterion_group!(benches, search);
criterion_main!(benches);
