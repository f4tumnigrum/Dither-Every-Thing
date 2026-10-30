//! `cargo bench -p dither-algo-halftone`. The M1 target is 1-bit error diffusion of a 1080p tone
//! plane in 15 ms or less on one thread; the M2 target 16-color Floyd–Steinberg of 1080p
//! (`color/floyd-steinberg/pico-8/srgb`) in 33 ms or less.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use dither_algo_halftone::{Method, Options, Quantize, Schedule, ToneRamp, diffuse, dither, method};
use dither_base::{CancelToken, Plane};
use dither_color::{Nearest, Palette, Space};

const SIZES: [(u32, u32); 2] = [(960, 540), (1920, 1080)];

fn photo_like(width: u32, height: u32) -> Plane<f32> {
    // Smooth gradients with fine detail, so neither branch prediction nor a flat area flatters a method.
    Plane::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        (0.5 + 0.35 * (u * 7.0 + v * 3.0).sin() * (v * 5.0).cos() + 0.1 * ((x * 13 + y * 7) % 17) as f32 / 17.0)
            .clamp(0.0, 1.0)
    })
}

/// Photo-like texture: a gradient under strong seeded noise, so dither patterns stay irregular the way
/// they do on real photos. Smooth inputs give regular patterns a branch predictor learns.
fn textured(width: u32, height: u32) -> Plane<f32> {
    Plane::from_fn(width, height, |x, y| {
        let noise = dither_base::hash::to_unit(dither_base::hash::coord(1, x, y, 0));
        (0.25 + 0.5 * x as f32 / width as f32 + 0.4 * (noise - 0.5)).clamp(0.0, 1.0)
    })
}

fn textured_tone(c: &mut Criterion) {
    let options = Options::default();
    let mut group = c.benchmark_group("textured");
    let (w, h) = SIZES[1];
    let input = textured(w, h);
    group.throughput(Throughput::Elements(u64::from(w * h)));
    for (palette_name, palette) in [("1bit", Palette::gray(2)), ("gray-4", Palette::gray(4))] {
        let ramp = ToneRamp::new(&palette, Space::Srgb);
        for name in ["floyd-steinberg", "atkinson"] {
            let m = method(name, &options).unwrap();
            let id = BenchmarkId::new(format!("{name}/{palette_name}"), format!("{w}x{h}"));
            group.bench_function(id, |b| {
                b.iter(|| {
                    dither(
                        Quantize::Tone {
                            input: &input,
                            ramp: &ramp,
                        },
                        &m,
                        [0, 0],
                        &CancelToken::never(),
                    )
                });
            });
        }
    }
    group.finish();
}

fn tone(c: &mut Criterion) {
    let options = Options::default();
    let palettes = [("1bit", Palette::gray(2)), ("gray-4", Palette::gray(4))];
    let mut group = c.benchmark_group("tone");
    for (w, h) in SIZES {
        let input = photo_like(w, h);
        group.throughput(Throughput::Elements(u64::from(w * h)));
        for name in [
            "floyd-steinberg",
            "atkinson",
            "jarvis-judice-ninke",
            "bayer-8",
            "blue-noise",
        ] {
            let m = method(name, &options).unwrap();
            for (palette_name, palette) in &palettes {
                let ramp = ToneRamp::new(palette, Space::Srgb);
                let id = BenchmarkId::new(format!("{name}/{palette_name}"), format!("{w}x{h}"));
                group.bench_function(id, |b| {
                    b.iter(|| {
                        dither(
                            Quantize::Tone {
                                input: &input,
                                ramp: &ramp,
                            },
                            &m,
                            [0, 0],
                            &CancelToken::never(),
                        )
                    });
                });
            }
        }
    }
    group.finish();
}

fn color(c: &mut Criterion) {
    let options = Options::default();
    let palette = Palette::named("pico-8").unwrap();
    let mut group = c.benchmark_group("color");
    let (w, h) = SIZES[1];
    let base = photo_like(w, h);
    let input = [base.clone(), base.map(|v| 1.0 - v), base.map(|v| v * 0.5)];
    group.throughput(Throughput::Elements(u64::from(w * h)));
    for space in [Space::Srgb, Space::Oklab] {
        let nearest = Nearest::new(&palette, space);
        for name in ["floyd-steinberg", "bayer-8"] {
            let m = method(name, &options).unwrap();
            let id = BenchmarkId::new(format!("{name}/pico-8/{}", space.name()), format!("{w}x{h}"));
            group.bench_function(id, |b| {
                b.iter(|| {
                    let quantize = Quantize::Color {
                        input: [&input[0], &input[1], &input[2]],
                        nearest: &nearest,
                    };
                    dither(quantize, &m, [0, 0], &CancelToken::never())
                });
            });
        }
    }
    group.finish();
}

/// Raster Floyd–Steinberg on one thread and as a wavefront, which give the same bits.
fn wavefront(c: &mut Criterion) {
    let options = Options {
        serpentine: false,
        ..Options::default()
    };
    let Some(Method::Diffusion(d)) = method("floyd-steinberg", &options) else {
        unreachable!("a kernel")
    };
    let (w, h) = SIZES[1];
    let base = photo_like(w, h);
    let input = [base.clone(), base.map(|v| 1.0 - v), base.map(|v| v * 0.5)];
    let palette = Palette::named("pico-8").unwrap();
    let nearest = Nearest::new(&palette, Space::Srgb);
    let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
    let mut group = c.benchmark_group("raster");
    group.throughput(Throughput::Elements(u64::from(w * h)));
    for (name, schedule) in [("serial", Schedule::Serial), ("wavefront", Schedule::Wavefront)] {
        let id = BenchmarkId::new(format!("floyd-steinberg/1bit/{name}"), format!("{w}x{h}"));
        group.bench_function(id, |b| {
            b.iter(|| {
                let quantize = Quantize::Tone {
                    input: &base,
                    ramp: &ramp,
                };
                diffuse(quantize, &d, schedule, &CancelToken::never())
            });
        });
        let id = BenchmarkId::new(format!("floyd-steinberg/pico-8/srgb/{name}"), format!("{w}x{h}"));
        group.bench_function(id, |b| {
            b.iter(|| {
                let quantize = Quantize::Color {
                    input: [&input[0], &input[1], &input[2]],
                    nearest: &nearest,
                };
                diffuse(quantize, &d, schedule, &CancelToken::never())
            });
        });
    }
    group.finish();
}

/// The other methods, once each: tone methods at 1080p, mixing at 540p, DBS on a small crop.
fn methods(c: &mut Criterion) {
    let options = Options::default();
    let mut group = c.benchmark_group("methods");
    let (w, h) = SIZES[1];
    let input = photo_like(w, h);
    let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
    group.throughput(Throughput::Elements(u64::from(w * h)));
    for name in [
        "sauvola",
        "otsu",
        "r2",
        "line-screen",
        "shiau-fan",
        "ostromoukhov",
        "zhou-fang",
        "riemersma",
        "dot-diffusion",
    ] {
        let m = method(name, &options).unwrap();
        let id = BenchmarkId::new(format!("{name}/1bit"), format!("{w}x{h}"));
        group.bench_function(id, |b| {
            b.iter(|| {
                let quantize = Quantize::Tone {
                    input: &input,
                    ramp: &ramp,
                };
                dither(quantize, &m, [0, 0], &CancelToken::never())
            });
        });
    }
    let (w, h) = SIZES[0];
    let base = photo_like(w, h);
    let planes = [base.clone(), base.map(|v| 1.0 - v), base.map(|v| v * 0.5)];
    let nearest = Nearest::new(&Palette::named("pico-8").unwrap(), Space::Linear);
    group.throughput(Throughput::Elements(u64::from(w * h)));
    for name in ["yliluoma-1", "yliluoma-2", "knoll"] {
        let m = method(name, &options).unwrap();
        let id = BenchmarkId::new(format!("{name}/pico-8/linear"), format!("{w}x{h}"));
        group.bench_function(id, |b| {
            b.iter(|| {
                let quantize = Quantize::Color {
                    input: [&planes[0], &planes[1], &planes[2]],
                    nearest: &nearest,
                };
                dither(quantize, &m, [0, 0], &CancelToken::never())
            });
        });
    }
    let small = photo_like(256, 256);
    group.throughput(Throughput::Elements(256 * 256));
    let m = method("dbs", &options).unwrap();
    group.bench_function(BenchmarkId::new("dbs/1bit", "256x256"), |b| {
        b.iter(|| {
            let quantize = Quantize::Tone {
                input: &small,
                ramp: &ramp,
            };
            dither(quantize, &m, [0, 0], &CancelToken::never())
        });
    });
    group.finish();
}

criterion_group!(benches, tone, textured_tone, color, wavefront, methods);
criterion_main!(benches);
