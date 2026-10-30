//! AM and FM screens: tiling, threshold distribution, measured ruling and angle, agreement with
//! ordered dithering, dot range limits.

use dither_algo_halftone::{Method, Quantize, ToneRamp, dither};
use dither_algo_print::{DotRange, DotShape, RangeMode, Screen, ScreenKind, ScreenSpec};
use std::collections::HashMap;

use dither_base::{CancelToken, Plane, Rect};
use proptest::prelude::*;

fn am(lpi: f64, angle: f64, shape: DotShape) -> Screen {
    Screen::am(&ScreenSpec {
        lpi,
        dpi: 600.0,
        angle,
        shape,
        max_tile: 2048,
    })
    .unwrap()
}

fn vector(screen: &Screen) -> ([i64; 2], i64) {
    match screen.kind() {
        ScreenKind::Am { vector, cells, .. } => (vector, cells),
        ScreenKind::Fm { .. } => panic!("not AM"),
    }
}

#[test]
fn a_45_degree_screen_tiles_seamlessly() {
    let screen = am(85.0, 45.0, DotShape::Round);
    assert!((screen.angle().unwrap() - 45.0).abs() < 1e-12);
    let n = i64::from(screen.size());
    let ([a, b], cells) = vector(&screen);
    // The tile is a period of the screen's lattice: (n, 0) and (0, n) are whole multiples of the
    // supercell vectors (a, -b) and (b, a), so dots continue across the tile edges.
    let norm = a * a + b * b;
    assert_eq!((n * a) % norm, 0);
    assert_eq!((n * b) % norm, 0);
    // A flat tint over four tiles: every dot, including those cut by tile edges, is the same size
    // to within one pixel.
    let size = 2 * n as u32;
    let cell_area = norm as f64 / (cells * cells) as f64;
    for step in 1..10 {
        let tint = step as f32 / 10.0;
        let plate = screen
            .screen(&Plane::new(size, size, tint), [0, 0], &CancelToken::never())
            .unwrap();
        let mut dots: HashMap<(i64, i64), (u32, u32)> = HashMap::new();
        for y in 0..size {
            for x in 0..size {
                let (px, py) = (2 * i64::from(x) + 1, 2 * i64::from(y) + 1);
                let i = (cells * (px * a - py * b)).div_euclid(2 * norm);
                let j = (cells * (px * b + py * a)).div_euclid(2 * norm);
                let dot = dots.entry((i, j)).or_default();
                dot.0 += 1;
                dot.1 += u32::from(plate.get(x, y));
            }
        }
        let whole: Vec<u32> = dots
            .values()
            .filter(|(pixels, _)| f64::from(*pixels) >= cell_area - 0.5)
            .map(|&(_, inked)| inked)
            .collect();
        assert!(
            whole.len() >= 4 * (n * n) as usize / cell_area as usize / 2,
            "{}",
            whole.len()
        );
        let (min, max) = (whole.iter().min().unwrap(), whole.iter().max().unwrap());
        assert!(max - min <= 1, "{tint}: dots of {min} to {max} pixels");
    }
}

#[test]
fn thresholds_cover_the_16_bit_range_evenly() {
    for screen in [
        am(85.0, 45.0, DotShape::Round),
        am(77.3, 15.0, DotShape::Euclidean),
        Screen::fm(32, 1, 2).unwrap(),
    ] {
        let thresholds = screen.matrix().thresholds();
        let count = thresholds.len();
        let mut bins = [0usize; 16];
        for &t in thresholds {
            bins[usize::from(t >> 12)] += 1;
        }
        for (i, &b) in bins.iter().enumerate() {
            let expected = count as f64 / 16.0;
            assert!((b as f64 - expected).abs() <= 1.0, "bin {i}: {b} of {count}");
        }
        let (min, max) = (thresholds.iter().min().unwrap(), thresholds.iter().max().unwrap());
        assert!(u32::from(*min) <= 65536 / count as u32 + 1);
        assert!(u32::from(*max) >= 65535 - 65536 / count as u32 - 1);
        assert_eq!(screen.threshold_map().thresholds.as_slice(), thresholds);
    }
}

/// The strongest spatial frequency of a periodic tile, by a discrete Fourier transform over
/// frequencies up to `limit` cycles per tile: `(kx, ky)` with ky pointing up the page.
fn peak(plate: &Plane<u8>, limit: i64) -> (i64, i64) {
    let n = plate.width() as usize;
    let tau = std::f64::consts::TAU;
    let mean = plate.as_slice().iter().map(|&v| f64::from(v)).sum::<f64>() / (n * n) as f64;
    let ks: Vec<i64> = (-limit..=limit).collect();
    // Row transforms at each kx, then column transforms.
    let rows: Vec<Vec<(f64, f64)>> = (0..n)
        .map(|y| {
            ks.iter()
                .map(|&k| {
                    plate
                        .row(y as u32)
                        .iter()
                        .enumerate()
                        .fold((0.0, 0.0), |(re, im), (x, &v)| {
                            let phase = -tau * (k * x as i64) as f64 / n as f64;
                            let v = f64::from(v) - mean;
                            (re + v * phase.cos(), im + v * phase.sin())
                        })
                })
                .collect()
        })
        .collect();
    let mut best = ((0, 0), 0.0);
    for (ix, &kx) in ks.iter().enumerate() {
        for &ky in &ks {
            if kx == 0 && ky == 0 {
                continue;
            }
            let (mut re, mut im) = (0.0, 0.0);
            for (y, row) in rows.iter().enumerate() {
                let phase = -tau * (ky * y as i64) as f64 / n as f64;
                let (r, i) = row[ix];
                re += r * phase.cos() - i * phase.sin();
                im += r * phase.sin() + i * phase.cos();
            }
            let power = re * re + im * im;
            if power > best.1 + 1e-6 {
                best = ((kx, -ky), power);
            }
        }
    }
    best.0
}

#[test]
fn measured_ruling_and_angle_match() {
    for (lpi, angle) in [(77.3, 0.0), (77.3, 15.0), (77.3, 45.0), (77.3, 75.0)] {
        let screen = am(lpi, angle, DotShape::Round);
        let n = screen.size();
        assert!(n <= 400, "{lpi} lpi at {angle}°: tile {n}");
        let plate = screen
            .screen(&Plane::new(n, n, 0.5), [0, 0], &CancelToken::never())
            .unwrap();
        let expected_radius = f64::from(n) * lpi / 600.0;
        let (kx, ky) = peak(&plate, (expected_radius * 1.5).ceil() as i64);
        let measured_lpi = (kx as f64).hypot(ky as f64) / f64::from(n) * 600.0;
        // Round dots look the same every 90°.
        let measured_angle = (ky as f64).atan2(kx as f64).to_degrees().rem_euclid(90.0);
        let reached = screen.angle().unwrap().rem_euclid(90.0);
        let angle_error = (measured_angle - reached + 45.0).rem_euclid(90.0) - 45.0;
        assert!(
            (measured_lpi / screen.lpi().unwrap() - 1.0).abs() < 1e-9,
            "{lpi} lpi {angle}°: measured {measured_lpi}"
        );
        assert!(
            angle_error.abs() < 1e-9,
            "{angle}°: measured {measured_angle}, reached {reached}"
        );
        assert!((screen.lpi().unwrap() / lpi - 1.0).abs() < 0.005);
        assert!(((angle - screen.angle().unwrap() + 45.0).rem_euclid(90.0) - 45.0).abs() < 0.1);
    }
}

#[test]
fn screening_is_ordered_dithering_of_the_tone() {
    let screen = am(85.0, 45.0, DotShape::Elliptical);
    let coverage = Plane::from_fn(90, 70, |x, y| ((x * 3 + y * 5) % 101) as f32 / 100.0);
    let cancel = CancelToken::never();
    let plate = screen.screen(&coverage, [0, 0], &cancel).unwrap();
    let tone = coverage.map(|c| 1.0 - c);
    let ramp = ToneRamp::from_tones(&[0.0, 1.0]);
    let method = Method::Ordered {
        map: screen.map(),
        spread: None,
    };
    let dithered = dither(
        Quantize::Tone {
            input: &tone,
            ramp: &ramp,
        },
        &method,
        [0, 0],
        &cancel,
    )
    .unwrap();
    assert_eq!(plate, dithered.map(|i| u8::from(i == 0)));
}

#[test]
fn coverage_rises_with_the_tint() {
    let screen = am(85.0, 45.0, DotShape::Euclidean);
    let n = screen.size();
    let mut last = 0.0;
    for step in 0..=20 {
        let c = step as f32 / 20.0;
        let plate = screen
            .screen(&Plane::new(n, n, c), [0, 0], &CancelToken::never())
            .unwrap();
        let measured = plate.as_slice().iter().map(|&v| f32::from(v)).sum::<f32>() / (n * n) as f32;
        assert!((measured - c).abs() <= 1.0 / (n * n) as f32 + 1e-6, "{c}: {measured}");
        assert!(measured >= last);
        last = measured;
    }
}

#[test]
#[expect(clippy::float_cmp, reason = "paper and solid plates measure exactly 0 and 1")]
fn dot_range_limits_hold_on_the_plate() {
    let screen = am(85.0, 45.0, DotShape::Round);
    let n = screen.size();
    let levels = 1.0 / (n * n) as f32;
    for mode in [RangeMode::Clip, RangeMode::Compress] {
        let range = DotRange {
            min: 0.08,
            max: 0.9,
            mode,
        };
        for step in 0..=200 {
            let c = step as f32 / 200.0;
            let limited = range.apply_plane(&Plane::new(n, n, c));
            let plate = screen.screen(&limited, [0, 0], &CancelToken::never()).unwrap();
            let measured = plate.as_slice().iter().map(|&v| f32::from(v)).sum::<f32>() * levels;
            assert!(
                measured == 0.0 || measured == 1.0 || (0.08 - levels..=0.9 + levels).contains(&measured),
                "{mode:?} {c}: {measured}"
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn tiles_screen_like_the_whole(x in 0u32..40, y in 0u32..40, w in 1u32..24, h in 1u32..24, angle in 0.0f64..90.0) {
        let screen = Screen::am(&ScreenSpec { lpi: 50.0, dpi: 300.0, angle, shape: DotShape::Square, max_tile: 256 }).unwrap();
        let coverage = Plane::from_fn(64, 64, |px, py| ((px * 7 + py * 13) % 64) as f32 / 63.0);
        let cancel = CancelToken::never();
        let whole = screen.screen(&coverage, [0, 0], &cancel).unwrap();
        let rect = Rect { x, y, width: w, height: h };
        let tile = screen.screen(&coverage.crop(rect), [x, y], &cancel).unwrap();
        prop_assert_eq!(tile, whole.crop(rect));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "paper and solid come out as exactly 0 and 1")]
    fn dot_range_output_is_printable(c in -0.5f32..1.5, min in 0.0f32..0.3, max in 0.7f32..1.0) {
        for mode in [RangeMode::Clip, RangeMode::Compress] {
            let v = DotRange { min, max, mode }.apply(c);
            prop_assert!(v == 0.0 || v == 1.0 || (min..=max).contains(&v), "{} → {}", c, v);
        }
    }
}
