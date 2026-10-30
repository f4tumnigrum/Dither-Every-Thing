//! Properties of palette generation, operations and the hardware modes (design §15.1).

use dither_algo_palette::hardware::{self, Dither, Mode, Options};
use dither_algo_palette::{Method, Settings, SortKey, cycle, generate, lock, sort};
use dither_base::{CancelToken, Plane};
use dither_color::{Palette, Rgb8};
use proptest::prelude::*;

fn rgb() -> impl Strategy<Value = Rgb8> {
    any::<[u8; 3]>().prop_map(|[r, g, b]| Rgb8::new(r, g, b))
}

/// Pixels with a few hundred distinct colors at most, sometimes far fewer.
fn pixels() -> impl Strategy<Value = Vec<Rgb8>> {
    (prop::collection::vec(rgb(), 1..300), 1usize..2000)
        .prop_map(|(colors, len)| (0..len).map(|i| colors[(i * 7919) % colors.len()]).collect())
}

fn method() -> impl Strategy<Value = Method> {
    prop::sample::select(Method::ALL.to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// The palette has the size asked for (or every distinct color, when there are fewer; Wu can
    /// also run out of occupied cells), locked colors come first and unchanged, and the same seed
    /// gives the same palette.
    #[test]
    fn generated_palettes_keep_size_and_locks(
        pixels in pixels(),
        method in method(),
        count in 1usize..=64,
        locked in prop::collection::vec(rgb(), 0..4),
        seed in any::<u64>(),
    ) {
        let mut unique_locked: Vec<Rgb8> = Vec::new();
        for c in &locked {
            if !unique_locked.contains(c) {
                unique_locked.push(*c);
            }
        }
        prop_assume!(unique_locked.len() <= count);
        let settings = Settings { count, locked: locked.clone(), seed, sample_factor: 10 };
        let never = CancelToken::never();
        let palette = generate(&pixels, method, &settings, &never).unwrap();
        let mut distinct: Vec<Rgb8> = pixels.clone();
        distinct.extend(&unique_locked);
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() <= count {
            prop_assert_eq!(palette.len(), distinct.len());
        } else if method == Method::Wu {
            prop_assert!(palette.len() <= count);
        } else {
            prop_assert_eq!(palette.len(), count);
        }
        prop_assert_eq!(&palette.colors()[..unique_locked.len()], &unique_locked[..]);
        prop_assert_eq!(generate(&pixels, method, &settings, &never).unwrap(), palette);
    }

    #[test]
    fn sorting_and_cycling_permute_colors(colors in prop::collection::vec(rgb(), 1..40), start in 0usize..40, len in 0usize..40, steps in -100i64..100) {
        let palette = Palette::new(colors).unwrap();
        let mut expected = palette.colors().to_vec();
        expected.sort();
        for key in SortKey::ALL {
            let mut got = sort(&palette, key, false).colors().to_vec();
            got.sort();
            prop_assert_eq!(&got, &expected);
        }
        let cycled = cycle(&palette, start, len, steps).unwrap();
        let mut got = cycled.colors().to_vec();
        got.sort();
        prop_assert_eq!(&got, &expected);
        let back = cycle(&cycled, start, len, -steps).unwrap();
        prop_assert_eq!(back, palette.clone());
        let locked = lock(&palette, &[Rgb8::new(1, 2, 3)]);
        prop_assert_eq!(locked.colors()[0], Rgb8::new(1, 2, 3));
    }
}

fn image(width: u32, height: u32, seed: u64) -> [Plane<f32>; 3] {
    [0, 1, 2].map(|k| {
        Plane::from_fn(width, height, |x, y| {
            let smooth = (x as f32 / width as f32 + k as f32 * 0.3 + y as f32 / height as f32 * 0.5) % 1.0;
            let noise = dither_base::hash::to_unit(dither_base::hash::coord(seed, x, y, k));
            (0.7 * smooth + 0.3 * noise).clamp(0.0, 1.0)
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// Every pixel is one of its cell's colors, every cell keeps to its machine's limit, and the
    /// attribute data describes the same cells.
    #[test]
    fn hardware_results_obey_their_machines(
        mode in prop::sample::select(Mode::ALL.to_vec()),
        dither in prop::sample::select(Dither::ALL.to_vec()),
        width in 4u32..70,
        height in 4u32..50,
        seed in any::<u64>(),
    ) {
        let planes = image(width, height, seed);
        let options = Options { dither, seed, ..Options::default() };
        let result = hardware::solve([&planes[0], &planes[1], &planes[2]], mode, &options, &CancelToken::never()).unwrap();
        prop_assert_eq!((result.indices.width(), result.indices.height()), (width, height));
        prop_assert_eq!(result.cell_colors.len(), (result.columns * result.rows) as usize);
        for y in 0..height {
            for x in 0..width {
                let cell = &result.cell_colors[result.cell_of(x, y)];
                prop_assert!(cell.contains(&result.indices.get(x, y)));
            }
        }
        for cell in &result.cell_colors {
            prop_assert!(!cell.is_empty() && cell.len() <= mode.colors_per_cell());
        }
        let cells = result.cell_colors.len();
        match &result.attributes {
            hardware::Attributes::ZxSpectrum { attributes } => {
                prop_assert_eq!(attributes.len(), cells);
                for (a, colors) in attributes.iter().zip(&result.cell_colors) {
                    let bright = (a >> 6) & 1;
                    let ink = bright * 8 + (a & 7);
                    let paper = bright * 8 + ((a >> 3) & 7);
                    prop_assert_eq!(colors, &vec![ink, paper]);
                }
            }
            hardware::Attributes::Nes { background, palettes, areas } => {
                prop_assert_eq!(areas.len(), cells);
                for (&area, colors) in areas.iter().zip(&result.cell_colors) {
                    let sub = palettes[usize::from(area)];
                    prop_assert_eq!(colors, &vec![*background, sub[0], sub[1], sub[2]]);
                }
            }
            hardware::Attributes::C64Hires { screen } => {
                for (s, colors) in screen.iter().zip(&result.cell_colors) {
                    prop_assert_eq!(colors, &vec![s >> 4, s & 15]);
                }
            }
            hardware::Attributes::C64Multicolor { background, screen, color } => {
                for ((s, c), colors) in screen.iter().zip(color).zip(&result.cell_colors) {
                    prop_assert_eq!(colors, &vec![*background, s >> 4, s & 15, *c]);
                }
            }
            hardware::Attributes::GameBoyColor { palettes, tiles } => {
                prop_assert_eq!(result.palette.len(), 32);
                for (&t, colors) in tiles.iter().zip(&result.cell_colors) {
                    prop_assert_eq!(colors, &(t * 4..t * 4 + 4).collect::<Vec<u8>>());
                }
                for (k, p) in palettes.iter().enumerate() {
                    for (j, &v) in p.iter().enumerate() {
                        prop_assert!(v < 0x8000);
                        let c = result.palette.colors()[k * 4 + j];
                        prop_assert_eq!(c.r >> 3, (v & 31) as u8);
                    }
                }
            }
            hardware::Attributes::Teletext { page } => {
                prop_assert_eq!(page.len(), cells);
                for row in page.chunks(result.columns as usize) {
                    // A row starts in text mode, so it cannot open with a mosaic.
                    prop_assert!(row[0] <= 0x20);
                }
                prop_assert!(page.iter().all(|&b| b < 0x80));
            }
        }
        // The same seed, the same result.
        let again = hardware::solve([&planes[0], &planes[1], &planes[2]], mode, &options, &CancelToken::never()).unwrap();
        prop_assert_eq!(again, result);
    }
}

#[test]
fn spectrum_cells_pick_the_two_colors_they_show() {
    // Left cell red and black stripes; right cell bright cyan on blue.
    let palette = hardware::spectrum_palette();
    let red = palette.colors()[2].linear();
    let (cyan, blue) = (palette.colors()[13].linear(), palette.colors()[9].linear());
    let planes = [0, 1, 2].map(|k| {
        Plane::from_fn(16, 8, |x, y| match (x < 8, y % 2 == 0) {
            (true, true) => red[k],
            (true, false) => 0.0,
            (false, true) => cyan[k],
            (false, false) => blue[k],
        })
    });
    let result = hardware::solve(
        [&planes[0], &planes[1], &planes[2]],
        Mode::ZxSpectrum,
        &Options::default(),
        &CancelToken::never(),
    )
    .unwrap();
    let mut left = result.cell_colors[0].clone();
    left.sort_unstable();
    let mut right = result.cell_colors[1].clone();
    right.sort_unstable();
    assert!(left == [0, 2] || left == [2, 8], "{left:?}");
    assert_eq!(right, [9, 13]);
    // Exact colors come out exactly.
    for y in 0..8 {
        for x in 0..16 {
            let c = result.palette.colors()[usize::from(result.indices.get(x, y))];
            let want = Rgb8::from_linear([planes[0].get(x, y), planes[1].get(x, y), planes[2].get(x, y)]);
            assert_eq!(c, want, "({x}, {y})");
        }
    }
}
