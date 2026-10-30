//! Physical mosaics: palettes, bill of materials and charts.

use dither_algo_print::{Bom, ChartOptions, MosaicOptions, MosaicPalette, area_average, chart, grid_size, quantize};
use dither_base::{CancelToken, Plane};
use dither_color::Rgb8;

fn gradient(w: u32, h: u32) -> [Plane<f32>; 3] {
    [
        Plane::from_fn(w, h, |x, _| x as f32 / w as f32),
        Plane::from_fn(w, h, |_, y| y as f32 / h as f32),
        Plane::from_fn(w, h, |x, y| ((x + y) % 7) as f32 / 7.0),
    ]
}

#[test]
fn bom_counts_equal_pixel_counts() {
    let range = MosaicPalette::builtin("perler").unwrap();
    let rgb = gradient(37, 23);
    for dither in [false, true] {
        let options = MosaicOptions {
            dither,
            ..MosaicOptions::default()
        };
        let indices = quantize([&rgb[0], &rgb[1], &rgb[2]], &range, &options, &CancelToken::never()).unwrap();
        let bom = Bom::new(&indices, &range);
        assert_eq!(bom.total(), 37 * 23);
        for entry in &bom.entries {
            let pixels = indices.as_slice().iter().filter(|&&i| i == entry.index).count() as u64;
            assert_eq!(entry.count, pixels, "{}", entry.code);
            assert_eq!(range.colors[usize::from(entry.index)].color, entry.color);
        }
        assert!(bom.entries.windows(2).all(|w| w[0].count >= w[1].count));
        assert_eq!(bom.size_mm(), [37.0 * 5.0, 23.0 * 5.0]);
        assert_eq!(bom.boards(29), 2);
        assert_eq!(bom.to_csv().lines().count(), bom.entries.len() + 1);
    }
}

#[test]
fn a_colour_limit_holds() {
    let range = MosaicPalette::builtin("artkal-s").unwrap();
    let rgb = gradient(30, 30);
    let options = MosaicOptions {
        max_colors: 6,
        ..MosaicOptions::default()
    };
    let indices = quantize([&rgb[0], &rgb[1], &rgb[2]], &range, &options, &CancelToken::never()).unwrap();
    let bom = Bom::new(&indices, &range);
    assert!(
        bom.entries.len() <= 6 && bom.entries.len() >= 4,
        "{}",
        bom.entries.len()
    );
}

#[test]
fn exact_colours_map_to_themselves() {
    let range = MosaicPalette::parse(
        "bricks",
        8.0,
        "21,Red,#c91a09\n24,Yellow,#f2cd37\n26,Black,#05131d\n1,White,#ffffff",
    )
    .unwrap();
    let colours: Vec<[f32; 3]> = range.colors.iter().map(|c| c.color.linear()).collect();
    let rgb: [Plane<f32>; 3] = std::array::from_fn(|c| Plane::from_fn(4, 1, |x, _| colours[x as usize][c]));
    let indices = quantize(
        [&rgb[0], &rgb[1], &rgb[2]],
        &range,
        &MosaicOptions::default(),
        &CancelToken::never(),
    )
    .unwrap();
    assert_eq!(indices.as_slice(), &[0, 1, 2, 3]);
    let bom = Bom::new(&indices, &range);
    assert_eq!(bom.size_mm(), [32.0, 8.0]);
}

#[test]
fn the_chart_shows_each_piece_in_its_colour() {
    let range = MosaicPalette::parse("two", 5.0, "A,Red,#ff0000\nB,Blue,#0000ff").unwrap();
    let indices = Plane::from_fn(6, 4, |x, y| u8::from((x + y) % 2 == 1));
    let bom = Bom::new(&indices, &range);
    let options = ChartOptions {
        cell: 12,
        major: 5,
        legend: true,
        board: 0,
    };
    let [r, g, b] = chart(&indices, &range, &bom, &options);
    assert!(r.width() > 6 * 12 && r.height() > 4 * 12 + 1);
    // Corner pixels of each cell carry its colour (symbols sit in the middle).
    let red = Rgb8::new(255, 0, 0).linear();
    let blue = Rgb8::new(0, 0, 255).linear();
    for y in 0..4u32 {
        for x in 0..6u32 {
            let expected = if (x + y) % 2 == 1 { blue } else { red };
            let (px, py) = (x * 12 + 2, y * 12 + 2);
            let got = [r.get(px, py), g.get(px, py), b.get(px, py)];
            assert_eq!(got, expected, "cell {x},{y}");
        }
    }
    // Each cell has a symbol: some pixels in its middle differ from its colour.
    let (cx, cy) = (12 + 6, 6);
    let differs = (cy - 4..cy + 4)
        .any(|y| (cx - 3..cx + 3).any(|x| (r.get(x, y) - red[0]).abs() > 1e-6 || (b.get(x, y) - red[2]).abs() > 1e-6));
    assert!(differs);
}

#[test]
fn grid_keeps_the_aspect_ratio() {
    assert_eq!(grid_size(640, 480, 40), (40, 30));
    assert_eq!(grid_size(10, 1000, 3), (3, 300));
    let plane = Plane::new(64, 48, 0.25);
    let small = area_average(&plane, 40, 30);
    assert!(small.as_slice().iter().all(|v| (v - 0.25).abs() < 1e-6));
}
