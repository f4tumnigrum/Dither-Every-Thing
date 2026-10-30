use super::*;

fn planes(width: u32, height: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> [Plane<f32>; 3] {
    [0, 1, 2].map(|k| Plane::from_fn(width, height, |x, y| f(x, y)[k]))
}

#[test]
fn every_mode_keeps_its_cells_in_their_colors() {
    let chart = planes(64, 48, |x, y| {
        let (u, v) = (x as f32 / 64.0, y as f32 / 48.0);
        [u, v * (1.0 - u), 1.0 - v]
    });
    for mode in Mode::ALL {
        for dither in Dither::ALL {
            let options = Options {
                dither,
                ..Options::default()
            };
            let input = [&chart[0], &chart[1], &chart[2]];
            let result = solve(input, mode, &options, &CancelToken::never()).unwrap();
            assert_eq!((result.indices.width(), result.indices.height()), (64, 48), "{mode:?}");
            assert_eq!(result.cell, mode.cell(), "{mode:?}");
            for y in 0..48 {
                for x in 0..64 {
                    let i = result.indices.get(x, y);
                    let cell = &result.cell_colors[result.cell_of(x, y)];
                    assert!(cell.contains(&i), "{mode:?} {dither:?} ({x}, {y}): {i} not in {cell:?}");
                    assert!(cell.len() <= mode.colors_per_cell());
                }
            }
        }
    }
}
