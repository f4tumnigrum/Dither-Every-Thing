//! CMYK and spot separation: primaries, and round trips through the overprint preview.

use dither_algo_print::{
    Grain, InkSet, Layer, PROCESS_ANGLES, PROCESS_INKS, Screen, ScreenSpec, Separation, SpotLut, overprint,
};
use dither_base::{CancelToken, Plane};
use dither_color::{Rgb8, linear_to_oklab};

fn delta_e(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (linear_to_oklab(a), linear_to_oklab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// A grid of colours over the sRGB cube, in linear light.
fn cube(steps: u32) -> Vec<[f32; 3]> {
    let level = |i: u32| dither_color::transfer::srgb_to_linear(i as f32 / (steps - 1) as f32);
    (0..steps * steps * steps)
        .map(|i| [level(i % steps), level(i / steps % steps), level(i / (steps * steps))])
        .collect()
}

fn planes(colors: &[[f32; 3]]) -> [Plane<f32>; 3] {
    let w = colors.len() as u32;
    std::array::from_fn(|c| Plane::from_fn(w, 1, |x, _| colors[x as usize][c]))
}

fn preview(inks: &InkSet, plates: &[Plane<f32>]) -> [Plane<f32>; 3] {
    let layers: Vec<Layer<'_>> = plates
        .iter()
        .map(|coverage| Layer {
            coverage,
            offset: [0.0, 0.0],
        })
        .collect();
    let size = (plates[0].width(), plates[0].height());
    overprint(inks, &layers, size, Grain::default(), &CancelToken::never()).unwrap()
}

#[test]
fn cmyk_of_pure_primaries() {
    let s = Separation::default();
    let cases = [
        ([0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]),
        ([1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0]),
        ([1.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.0, 1.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 1.0, 0.0]),
        ([0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 0.0]),
        ([1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
    ];
    for (rgb, expected) in cases {
        let got = s.separate(rgb);
        for (g, e) in got.iter().zip(expected) {
            assert!((g - e).abs() < 1e-5, "{rgb:?}: {got:?}");
        }
    }
    assert_eq!(PROCESS_ANGLES, [15.0, 75.0, 0.0, 45.0]);
}

#[test]
fn cmyk_round_trips_through_the_preview() {
    let colors = cube(9);
    let rgb = planes(&colors);
    let separation = Separation {
        ink_limit: 4.0,
        ..Separation::default()
    };
    let plates = separation
        .separate_planes([&rgb[0], &rgb[1], &rgb[2]], &CancelToken::never())
        .unwrap();
    let inks = InkSet::new([1.0; 3], &PROCESS_INKS).unwrap();
    let back = preview(&inks, &plates);
    for (x, &original) in colors.iter().enumerate() {
        let x = x as u32;
        let got = [back[0].get(x, 0), back[1].get(x, 0), back[2].get(x, 0)];
        assert!(delta_e(original, got) < 1e-3, "{original:?} → {got:?}");
    }
}

#[test]
fn screened_cmyk_plates_average_back_to_the_colour() {
    // Screened at the process angles, a flat colour's plates print the right coverage on average.
    let separation = Separation::default();
    let colour = Rgb8::new(70, 140, 200).linear();
    let inks = separation.separate(colour);
    let size = 240;
    for (k, angle) in PROCESS_ANGLES.iter().enumerate() {
        let screen = Screen::am(&ScreenSpec {
            lpi: 60.0,
            dpi: 600.0,
            angle: *angle,
            ..ScreenSpec::default()
        })
        .unwrap();
        let plate = screen
            .screen(&Plane::new(size, size, inks[k]), [0, 0], &CancelToken::never())
            .unwrap();
        let mean = plate.as_slice().iter().map(|&v| f32::from(v)).sum::<f32>() / (size * size) as f32;
        assert!((mean - inks[k]).abs() < 0.01, "plate {k}: {mean} for {}", inks[k]);
    }
}

#[test]
fn spot_separation_round_trips_in_gamut_colours() {
    // A three-ink Riso set: blue, fluorescent pink, yellow on slightly warm paper.
    let paper = Rgb8::new(250, 247, 240).linear();
    let swatches = [Rgb8::new(0, 120, 191), Rgb8::new(255, 72, 176), Rgb8::new(255, 232, 0)];
    let inks = InkSet::new(paper, &swatches.map(Rgb8::linear)).unwrap();
    let lut = SpotLut::build(&inks, 33, &CancelToken::never()).unwrap();
    // In-gamut colours: mixes of the inks themselves.
    let mut colors = Vec::new();
    for i in 0..6 {
        for j in 0..6 {
            for k in 0..6 {
                colors.push(inks.mix(&[i as f32 / 5.0, j as f32 / 5.0, k as f32 / 5.0]));
            }
        }
    }
    let rgb = planes(&colors);
    let plates = lut
        .separate([&rgb[0], &rgb[1], &rgb[2]], &CancelToken::never())
        .unwrap();
    assert_eq!(plates.len(), 3);
    let back = preview(&inks, &plates);
    let mut worst = 0.0f32;
    let mut total = 0.0f32;
    for (x, &original) in colors.iter().enumerate() {
        let x = x as u32;
        let got = [back[0].get(x, 0), back[1].get(x, 0), back[2].get(x, 0)];
        let d = delta_e(original, got);
        worst = worst.max(d);
        total += d;
    }
    let mean = total / colors.len() as f32;
    // The table interpolates between solved nodes; 0.02 in OKLab is about 2 ΔE.
    assert!(mean < 0.006, "mean {mean}");
    assert!(worst < 0.03, "worst {worst}");
}

#[test]
fn two_inks_reach_their_own_mixes_exactly() {
    let inks = InkSet::new(
        [1.0; 3],
        &[Rgb8::new(0, 0, 0).linear(), Rgb8::new(230, 40, 50).linear()],
    )
    .unwrap();
    for c in [[0.0f32, 0.0], [0.3, 0.6], [1.0, 0.2], [0.5, 1.0]] {
        let target = inks.mix(&c);
        let found = inks.solve(target);
        assert!(delta_e(inks.mix(&found[..2]), target) < 1e-3, "{c:?} → {found:?}");
    }
}
