//! The grid search always gives the plain scan's answer, for any palette and metric.

use dither_color::{GRID_FROM, Matcher, Metric, Palette, Rgb8};
use proptest::prelude::*;

fn metric() -> impl Strategy<Value = Metric> {
    prop::sample::select(Metric::ALL.to_vec())
}

/// Palettes large enough for the grid, sometimes with repeats and near twins to test ties.
fn palette() -> impl Strategy<Value = Palette> {
    (
        prop::collection::vec(any::<[u8; 3]>(), GRID_FROM + 1..=256),
        any::<u8>(),
    )
        .prop_map(|(colors, twins)| {
            let mut colors: Vec<Rgb8> = colors.into_iter().map(|[r, g, b]| Rgb8::new(r, g, b)).collect();
            let n = colors.len();
            for k in 0..usize::from(twins % 8) {
                colors[(k * 37 + 5) % n] = colors[(k * 11) % n];
            }
            Palette::new(colors).unwrap()
        })
}

/// Linear-light queries, mostly in gamut, some a little outside as diffused error leaves them.
fn queries() -> impl Strategy<Value = Vec<[f32; 3]>> {
    prop::collection::vec(prop::array::uniform3(-0.05f32..1.05), 1..200)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn grid_equals_plain_scan(palette in palette(), metric in metric(), queries in queries()) {
        let matcher = Matcher::new(&palette, metric);
        prop_assert!(matcher.uses_grid());
        for q in queries {
            let c = metric.coords(q);
            prop_assert_eq!(matcher.find(c), matcher.find_plain(c), "{:?} {:?}", metric, q);
        }
    }

    #[test]
    fn palette_colors_find_themselves_or_an_equal_twin(palette in palette(), metric in metric()) {
        let matcher = Matcher::new(&palette, metric);
        for (i, color) in palette.colors().iter().enumerate() {
            let found = matcher.find_linear(color.linear());
            prop_assert!(found <= i);
            prop_assert_eq!(palette.colors()[found], *color);
        }
    }
}
