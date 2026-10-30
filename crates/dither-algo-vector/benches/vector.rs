//! `cargo bench -p dither-algo-vector`. Weighted Voronoi stippling of a 1080p density with 10k
//! points (one Lloyd iteration, and a short full run), Poisson-disk sampling, and a TSP tour
//! through 10k points.

use criterion::{Criterion, criterion_group, criterion_main};
use dither_algo_vector::{
    Density, PoissonOptions, StippleOptions, TspOptions, lloyd_step, nearest_neighbour_tour, poisson, stipple, tsp,
};
use dither_base::{CancelToken, Plane, hash};

/// A photo-like density: smooth shapes with seeded grain, and some bare paper.
fn density(width: u32, height: u32) -> Density {
    let plane = Plane::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let shape = 0.5 + 0.4 * libm::sinf(u * 7.0 + v * 3.0) * libm::cosf(v * 5.0);
        let grain = 0.1 * (hash::to_unit(hash::coord(1, x, y, 0)) - 0.5);
        1.0 - (shape + grain).clamp(0.0, 1.0)
    });
    Density::from_plane(&plane)
}

fn stippling(c: &mut Criterion) {
    let density = density(1920, 1080);
    let cancel = CancelToken::never();
    let mut group = c.benchmark_group("stipple");
    group.sample_size(10);
    let sampler_options = StippleOptions {
        count: 10_000,
        iterations: 0,
        ..StippleOptions::default()
    };
    // Sites from a zero-iteration run: density-proportional placements.
    let sites: Vec<[f32; 2]> = stipple(&density, &sampler_options, &mut |_| true, &cancel)
        .unwrap()
        .points
        .points
        .iter()
        .map(|p| [p.x, p.y])
        .collect();
    group.bench_function("lloyd-step/10k/1920x1080", |b| {
        b.iter_batched(
            || sites.clone(),
            |mut sites| lloyd_step(&density, &mut sites, 1, &cancel).unwrap(),
            criterion::BatchSize::LargeInput,
        );
    });
    let options = StippleOptions {
        count: 10_000,
        iterations: 10,
        tolerance: 0.0,
        report_every: 100,
        ..StippleOptions::default()
    };
    group.bench_function("stipple-10-iterations/10k/1920x1080", |b| {
        b.iter(|| stipple(&density, &options, &mut |_| true, &cancel).unwrap());
    });
    group.bench_function("poisson/r2/1920x1080", |b| {
        b.iter(|| poisson(&density, &PoissonOptions::default(), &cancel).unwrap());
    });
    group.finish();
}

fn tour(c: &mut Criterion) {
    let points: Vec<[f32; 2]> = (0..10_000u64)
        .map(|i| {
            let h = hash::derive(42, i);
            [hash::to_unit(h) * 1920.0, hash::to_unit(hash::mix64(h)) * 1080.0]
        })
        .collect();
    let cancel = CancelToken::never();
    let mut group = c.benchmark_group("tsp");
    group.sample_size(10);
    group.bench_function("nearest-neighbour/10k", |b| b.iter(|| nearest_neighbour_tour(&points)));
    group.bench_function("2-opt+or-opt/10k", |b| {
        b.iter(|| tsp(&points, &TspOptions::default(), None, &mut |_| true, &cancel).unwrap());
    });
    group.finish();
}

criterion_group!(benches, stippling, tour);
criterion_main!(benches);
