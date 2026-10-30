//! Outline fonts end to end, with the OFL-licensed Space Mono subset that the composite crate's
//! tests carry (`crates/dither-algo-composite/tests/fonts`, license next to it).

use std::sync::Arc;

use dither_algo_text::encode::svg::{SvgOptions, write_paths};
use dither_algo_text::{AtlasOptions, Charset, Font, GlyphSet, build};
use dither_base::{Cell, CharGrid};

fn space_mono() -> Option<Font> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../dither-algo-composite/tests/fonts/SpaceMono-Regular-latin.ttf"
    );
    match std::fs::read(path) {
        Ok(bytes) => Some(Font::parse(&bytes).expect("Space Mono parses")),
        Err(e) => {
            eprintln!("skipping: {path}: {e}");
            None
        }
    }
}

#[test]
fn cells_come_from_the_metrics() {
    let Some(font) = space_mono() else { return };
    let m = font.metrics(20.0, 0, 0);
    // Space Mono advances 612/1000 em and its line is 1.48 em: about 12 × 30 at 20 px.
    assert_eq!(m.cell, (12, 30));
    assert!(m.baseline > 15.0 && m.baseline < 25.0, "{}", m.baseline);
    let tracked = font.metrics(20.0, 2, -4);
    assert_eq!(tracked.cell, (14, 26));
}

#[test]
fn glyphs_rasterize_with_sensible_coverage_and_shape() {
    let Some(font) = space_mono() else { return };
    let options = AtlasOptions {
        charset: Charset::Ascii,
        size: 24.0,
        ..AtlasOptions::default()
    };
    let atlas = build(Some(&font), &options).unwrap();
    assert_eq!(atlas.len(), 95);
    let set = GlyphSet::new(Arc::new(atlas));
    let density = |c: char| set.info[set.index_of(c).unwrap()].density;
    assert_eq!(density(' '), 0.0);
    assert!(density('@') > density('.'));
    assert!(density('M') > density('-'));
    assert!(density('#') < 0.5);
    let orientation = |c: char| set.info[set.index_of(c).unwrap()].orientation;
    assert!(orientation('-').min(std::f32::consts::PI - orientation('-')) < 0.2);
    assert!((orientation('|') - std::f32::consts::FRAC_PI_2).abs() < 0.2);
    // The baseline leaves room for descenders: 'g' has ink below it, 'x' none.
    let baseline = font.metrics(24.0, 0, 0).baseline as u32;
    let (w, h) = set.atlas.cell;
    let below = |c: char| -> f32 {
        set.atlas.coverage[set.index_of(c).unwrap()][((baseline + 1) * w) as usize..]
            .iter()
            .sum()
    };
    assert!(below('g') > 2.0 && below('x') < 0.1, "{} {}", below('g'), below('x'));
    let last_row: f32 = set.atlas.coverage[set.index_of('g').unwrap()][((h - 1) * w) as usize..]
        .iter()
        .sum();
    assert!(last_row < 0.5, "{last_row}");
}

#[test]
fn outlines_become_svg_paths() {
    let Some(font) = space_mono() else { return };
    let mut grid = CharGrid::new(2, 1, (12, 30), 0);
    grid.set(0, 0, Cell::new('O', 0xffffff, 0));
    grid.set(1, 0, Cell::new('█', 0xff0000, 0));
    let atlas = AtlasOptions {
        size: 20.0,
        ..AtlasOptions::default()
    };
    let svg = String::from_utf8(write_paths(&grid, Some(&font), &atlas, &SvgOptions::default())).unwrap();
    // The O has curves from the font; the block is one procedural rectangle.
    assert!(svg.contains('Q') || svg.contains('C'), "{svg}");
    assert!(svg.contains("fill=\"#ff0000\" d=\"M12 0L24 0L24 30L12 30Z\""), "{svg}");
}
