//! Tiles equal the whole (§7.7): a neighbourhood filter run on a tile with a halo of its radius,
//! then cut back to the tile, matches the same tile of the filtered whole. This also pins the radii
//! the nodes declare for their halos.

use dither_algo_filter::{
    Anisotropic, Denoise, Etf, Morph, Operator, Shape, Xdog, anisotropic_kuwahara, bilateral, blur, box_blur, denoise,
    etf, gradient, guided, kuwahara, median, morphology, xdog,
};
use dither_base::{CancelToken, Plane, Rect};
use proptest::prelude::*;

fn picture(width: u32, height: u32, seed: u64) -> Plane<f32> {
    Plane::from_fn(width, height, |x, y| {
        let noise = dither_base::hash::to_unit(dither_base::hash::coord(seed, x, y, 0));
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let disc = if (u - 0.4).powi(2) + (v - 0.6).powi(2) < 0.05 {
            0.4
        } else {
            0.0
        };
        (0.2 * u + 0.3 * v + disc + 0.2 * noise).clamp(0.0, 1.0)
    })
}

/// Checks `filter` on the tile `rect` with a halo of `halo` against the whole.
fn tile_matches(input: &Plane<f32>, rect: Rect, halo: u32, tolerance: f32, filter: &dyn Fn(&Plane<f32>) -> Plane<f32>) {
    let whole = filter(input).crop(rect);
    let outer = Rect::new(
        rect.x - halo,
        rect.y - halo,
        rect.width + 2 * halo,
        rect.height + 2 * halo,
    );
    let tile = filter(&input.crop(outer)).crop(Rect::new(halo, halo, rect.width, rect.height));
    let worst = whole
        .as_slice()
        .iter()
        .zip(tile.as_slice())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst <= tolerance, "{worst} at {rect:?} with halo {halo}");
}

fn first(planes: Vec<Plane<f32>>) -> Plane<f32> {
    planes.into_iter().next().expect("a plane")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    #[test]
    fn tiles_equal_the_whole(seed in 0u64..1000, x in 40u32..60, y in 40u32..60, w in 1u32..24, h in 1u32..24) {
        let input = picture(140, 140, seed);
        let rect = Rect::new(x, y, w, h);
        let never = CancelToken::never();
        // Per-sample sums in a fixed order give exactly the same bits.
        tile_matches(&input, rect, 6, 0.0, &|p| blur(p, 2.0));
        tile_matches(&input, rect, 6, 0.0, &|p| first(bilateral(&[p], 3.0, 0.1, &never).unwrap()));
        tile_matches(&input, rect, 1, 0.0, &|p| gradient(p, Operator::Scharr)[0].clone());
        tile_matches(&input, rect, 5, 0.0, &|p| morphology(p, Morph::Dilate, 5, Shape::Disc));
        tile_matches(&input, rect, 6, 0.0, &|p| morphology(p, Morph::Open, 3, Shape::Square));
        tile_matches(&input, rect, 4, 0.0, &|p| first(denoise(&[p], &Denoise::default(), &never).unwrap()));
        tile_matches(&input, rect, 1 + 5 * 3, 0.0, &|p| etf(p, &Etf::default(), &never).unwrap()[0].clone());
        tile_matches(&input, rect, 5, 0.0, &|p| xdog(p, &Xdog::default()));
        // Running sums and summed-area tables restart at different rows in a tile.
        tile_matches(&input, rect, 4, 1e-6, &|p| box_blur(p, 4));
        tile_matches(&input, rect, 8, 1e-5, &|p| guided(p, p, 4, 0.01));
        tile_matches(&input, rect, 5, 1e-6, &|p| first(kuwahara(&[p], 5, &never).unwrap()));
        let settings = Anisotropic { radius: 3.0, ..Anisotropic::default() };
        tile_matches(&input, rect, 2 * 3 + 1 + 6, 1e-6, &|p| first(anisotropic_kuwahara(&[p], &settings, &never).unwrap()));
        tile_matches(&input, rect, 3, 0.0, &|p| median(p, 3, &never).unwrap());
    }
}
