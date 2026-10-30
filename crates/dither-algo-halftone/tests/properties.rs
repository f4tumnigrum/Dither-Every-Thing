//! Properties every method keeps, on random inputs.

mod common;

use common::*;
use dither_algo_halftone::{ALGORITHMS, Family, KERNELS, Method, Options, Quantize, ToneRamp, dither};
use dither_base::{CancelToken, Plane, Rect};
use dither_color::{Nearest, Palette, Rgb8, Space};
use proptest::prelude::*;

fn options() -> Options {
    Options {
        blue_noise_size: 16,
        ..Options::default()
    }
}

fn plane(width: u32, height: u32) -> impl Strategy<Value = Plane<f32>> {
    prop::collection::vec(0.0f32..=1.0, (width * height) as usize)
        .prop_map(move |data| Plane::from_vec(width, height, data).unwrap())
}

fn sized_plane() -> impl Strategy<Value = Plane<f32>> {
    (1u32..40, 1u32..40).prop_flat_map(|(w, h)| plane(w, h))
}

/// Threshold methods that read beyond the pixel: adaptive ones its neighbourhood, so a tile needs a
/// halo (tested below), and Otsu the whole image's histogram. Neither keeps palette tones: adaptive
/// ones give only the darkest and lightest colors, and Otsu's classes follow the histogram.
const STATISTICAL: [&str; 4] = ["adaptive-mean", "sauvola", "bradley", "otsu"];

fn ordered_names() -> impl Strategy<Value = &'static str> {
    let names: Vec<&str> = ALGORITHMS
        .iter()
        .filter(|a| !matches!(a.family, Family::Diffusion | Family::Optimization) && !STATISTICAL.contains(&a.name))
        .map(|a| a.name)
        .collect();
    prop::sample::select(names)
}

fn any_name() -> impl Strategy<Value = &'static str> {
    prop::sample::select(ALGORITHMS.iter().map(|a| a.name).collect::<Vec<_>>())
}

fn palette() -> impl Strategy<Value = Palette> {
    prop::collection::vec(any::<[u8; 3]>(), 1..12)
        .prop_map(|c| Palette::new(c.into_iter().map(|[r, g, b]| Rgb8::new(r, g, b)).collect()).unwrap())
}

fn space() -> impl Strategy<Value = Space> {
    prop::sample::select(Space::ALL.to_vec())
}

fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(work)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn indices_stay_in_the_palette(input in sized_plane(), palette in palette(), space in space(), name in any_name()) {
        let method = named(name, &options());
        let ramp = ToneRamp::new(&palette, space);
        let out = dither(Quantize::Tone { input: &input, ramp: &ramp }, &method, [0, 0], &CancelToken::never()).unwrap();
        prop_assert!(out.as_slice().iter().all(|&i| usize::from(i) < palette.len()));
        let nearest = Nearest::new(&palette, space);
        let quantize = Quantize::Color { input: [&input, &input, &input], nearest: &nearest };
        let out = dither(quantize, &method, [0, 0], &CancelToken::never()).unwrap();
        prop_assert!(out.as_slice().iter().all(|&i| usize::from(i) < palette.len()));
    }

    #[test]
    fn a_tile_matches_the_whole(
        input in sized_plane(),
        name in ordered_names(),
        corner in (0.0f64..1.0, 0.0f64..1.0, 0.0f64..1.0, 0.0f64..1.0),
    ) {
        let method = named(name, &options());
        let ramp = ToneRamp::new(&Palette::gray(3), Space::Srgb);
        let whole = dither(Quantize::Tone { input: &input, ramp: &ramp }, &method, [0, 0], &CancelToken::never()).unwrap();
        let (w, h) = (input.width(), input.height());
        let x = (corner.0 * f64::from(w)) as u32;
        let y = (corner.1 * f64::from(h)) as u32;
        let rect = Rect::new(x, y, 1 + (corner.2 * f64::from(w - x - 1)) as u32, 1 + (corner.3 * f64::from(h - y - 1)) as u32);
        let tile = input.crop(rect);
        let out = dither(Quantize::Tone { input: &tile, ramp: &ramp }, &method, [x, y], &CancelToken::never()).unwrap();
        prop_assert_eq!(out, whole.crop(rect));
    }

    #[test]
    fn thread_count_does_not_matter(input in sized_plane(), name in any_name(), palette in palette()) {
        let method = named(name, &options());
        let nearest = Nearest::new(&palette, Space::Oklab);
        let run = || {
            let quantize = Quantize::Color { input: [&input, &input, &input], nearest: &nearest };
            dither(quantize, &method, [0, 0], &CancelToken::never()).unwrap()
        };
        prop_assert_eq!(in_pool(1, run), in_pool(3, run));
    }

    #[test]
    fn palette_tones_come_back_unchanged(
        picks in prop::collection::vec(0usize..5, 1..400),
        width in 1u32..20,
        name in any_name(),
    ) {
        // TPDF noise reaches a whole level either way by design, so only the darkest and lightest
        // tones come back unchanged.
        prop_assume!(name != "threshold" && name != "tpdf" && !STATISTICAL.contains(&name));
        let palette = Palette::gray(5);
        let ramp = ToneRamp::new(&palette, Space::Srgb);
        let height = (picks.len() as u32).div_ceil(width);
        let at = |x: u32, y: u32| picks[((y * width + x) as usize) % picks.len()];
        let input = Plane::from_fn(width, height, |x, y| ramp.tone(at(x, y)));
        let method = named(name, &options());
        let out = dither(Quantize::Tone { input: &input, ramp: &ramp }, &method, [0, 0], &CancelToken::never()).unwrap();
        prop_assert_eq!(out, Plane::from_fn(width, height, |x, y| ramp.palette_index(at(x, y))));
    }

    #[test]
    fn diffusion_keeps_the_average(level in 0.02f32..0.98, kernel in prop::sample::select(KERNELS.to_vec())) {
        prop_assume!(kernel.name() != "atkinson");
        let input = Plane::new(96, 96, level);
        let out = tone(&input, &Palette::gray(2), Space::Linear, &Method::Diffusion(dither_algo_halftone::Diffusion::new(&kernel)));
        let tones = tones_of(&out, Space::Linear);
        let mean = tones.as_slice().iter().sum::<f32>() / tones.len() as f32;
        prop_assert!((mean - level).abs() < 0.02, "{} at {level}: {mean}", kernel.name());
    }
}

#[test]
fn cancelled_work_stops() {
    let input = ramp(64, 64);
    let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
    let cancel = CancelToken::new();
    cancel.cancel();
    for name in ["bayer-8", "floyd-steinberg"] {
        let method = named(name, &options());
        let result = dither(
            Quantize::Tone {
                input: &input,
                ramp: &ramp,
            },
            &method,
            [0, 0],
            &cancel,
        );
        assert!(result.is_err(), "{name}");
    }
}

/// Threads for the wavefront checks: one, a few, an odd count and more than the rows in flight
/// some images allow.
const POOLS: [usize; 4] = [1, 2, 3, 8];

#[test]
fn the_wavefront_matches_the_serial_scan() {
    use dither_algo_halftone::{Diffusion, Schedule, diffuse};
    let palette = Palette::named("pico-8").unwrap();
    let ramp = ToneRamp::new(&Palette::gray(3), Space::Srgb);
    // Narrow, tall, wide and around the chunk width, so rows wait on each other in every way.
    for (w, h) in [(1, 9), (3, 17), (63, 21), (64, 5), (65, 40), (130, 33), (200, 7)] {
        let input = Plane::from_fn(w, h, |x, y| ((x * 31 + y * 17) % 101) as f32 / 100.0);
        let [a, b, c] = hues(w.max(2), h.max(2), Space::Oklab).map(|p| p.crop(Rect::new(0, 0, w, h)));
        let nearest = Nearest::new(&palette, Space::Oklab);
        for kernel in KERNELS {
            for serpentine in [false, true] {
                let d = Diffusion {
                    serpentine,
                    clamp: Some(0.4),
                    ..Diffusion::new(kernel)
                };
                let tone = Quantize::Tone {
                    input: &input,
                    ramp: &ramp,
                };
                let color = Quantize::Color {
                    input: [&a, &b, &c],
                    nearest: &nearest,
                };
                for quantize in [tone, color] {
                    let serial = diffuse(quantize, &d, Schedule::Serial, &CancelToken::never()).unwrap();
                    for threads in POOLS {
                        let wave = in_pool(threads, || {
                            diffuse(quantize, &d, Schedule::Wavefront, &CancelToken::never()).unwrap()
                        });
                        assert_eq!(
                            wave,
                            serial,
                            "{} {w}×{h} serpentine {serpentine} on {threads}",
                            kernel.name()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_automatic_schedule_matches_on_large_images() {
    use dither_algo_halftone::{Diffusion, Schedule, diffuse};
    let input = ramp(640, 240);
    let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
    let d = Diffusion {
        serpentine: false,
        ..Diffusion::new(dither_algo_halftone::Kernel::by_name("jarvis-judice-ninke").unwrap())
    };
    let quantize = Quantize::Tone {
        input: &input,
        ramp: &ramp,
    };
    let serial = diffuse(quantize, &d, Schedule::Serial, &CancelToken::never()).unwrap();
    for threads in POOLS {
        let auto = in_pool(threads, || {
            diffuse(quantize, &d, Schedule::Auto, &CancelToken::never()).unwrap()
        });
        assert_eq!(auto, serial, "{threads} threads");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn the_same_seed_gives_the_same_result(input in sized_plane(), name in any_name(), seed in any::<u64>(), frame in 0u32..100) {
        let options = Options { seed, frame, ..options() };
        let ramp = ToneRamp::new(&Palette::gray(4), Space::Srgb);
        let run = || dither(Quantize::Tone { input: &input, ramp: &ramp }, &named(name, &options), [0, 0], &CancelToken::never()).unwrap();
        prop_assert_eq!(run(), run());
    }

    #[test]
    fn adaptive_tiles_with_a_halo_match_the_whole(
        input in sized_plane(),
        name in prop::sample::select(vec!["adaptive-mean", "sauvola", "bradley"]),
        radius in 1u32..6,
        corner in (0.0f64..1.0, 0.0f64..1.0, 0.0f64..1.0, 0.0f64..1.0),
    ) {
        use dither_algo_halftone::adaptive_threshold;
        let Some(Method::Adaptive(mut a)) = named(name, &options()).into() else { unreachable!() };
        a.radius = radius;
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
        let never = CancelToken::never();
        let whole = adaptive_threshold(&input, &ramp, &a, input.rect(), &never).unwrap();
        let (w, h) = (input.width(), input.height());
        let x = (corner.0 * f64::from(w)) as u32;
        let y = (corner.1 * f64::from(h)) as u32;
        let rect = Rect::new(x, y, 1 + (corner.2 * f64::from(w - x - 1)) as u32, 1 + (corner.3 * f64::from(h - y - 1)) as u32);
        // The tile grown by the halo, clipped to the image.
        let halo = a.halo();
        let (hx, hy) = (x.saturating_sub(halo), y.saturating_sub(halo));
        let grown = Rect::new(hx, hy, (x + rect.width + halo).min(w) - hx, (y + rect.height + halo).min(h) - hy);
        let part = adaptive_threshold(&input.crop(grown), &ramp, &a, Rect::new(x - hx, y - hy, rect.width, rect.height), &never).unwrap();
        prop_assert_eq!(part, whole.crop(rect));
    }
}
