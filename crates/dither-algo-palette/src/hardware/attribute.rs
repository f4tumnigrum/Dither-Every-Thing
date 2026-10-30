//! Modes where each cell picks its colors freely from the machine's palette: ZX Spectrum and C64.

use dither_base::{CancelToken, Plane};

use super::cells::{Grid, best_subset, ranked};
use super::{Attributes, Constrained, Options, dither, palette_coords, per_cell, spectrum_palette};
use crate::Error;

/// How many of the colors a C64 multicolour cell uses most are tried in combinations.
const MULTICOLOR_CANDIDATES: usize = 8;

/// How many of the most used colors are tried as the C64 multicolour background.
const BACKGROUND_TRIALS: usize = 3;

fn grid_of(input: &[Plane<f32>; 3], cell: [u32; 2]) -> Grid {
    Grid::new(input[0].width(), input[0].height(), cell)
}

/// ZX Spectrum: each 8×8 cell shows an ink and a paper from one BRIGHT half of the palette.
pub(super) fn spectrum(input: &[Plane<f32>; 3], options: &Options, cancel: &CancelToken) -> Result<Constrained, Error> {
    let palette = spectrum_palette();
    let coords = palette_coords(&palette, options.space);
    let grid = grid_of(input, [8, 8]);
    let planes = input.each_ref();
    let cells = per_cell(grid.len(), cancel, |i| {
        let samples = grid.pixels(planes, i);
        let mut best = (Vec::new(), f64::INFINITY);
        for bright in 0..2usize {
            let candidates: Vec<usize> = (bright * 8..bright * 8 + 8).collect();
            let (chosen, cost) = best_subset(&samples, &coords, &[], &candidates, 2);
            if cost < best.1 {
                best = (chosen, cost);
            }
        }
        // Paper is the color most of the cell is nearest to.
        let order = ranked(&samples, &coords, &best.0);
        let (paper, ink) = (order[0], order[1]);
        let bright = paper / 8;
        let attribute = ((bright << 6) | ((paper % 8) << 3) | (ink % 8)) as u8;
        (vec![ink as u8, paper as u8], attribute)
    })?;
    let (allowed, attributes): (Vec<Vec<u8>>, Vec<u8>) = cells.into_iter().unzip();
    let indices = dither::dither(input, &coords, &grid, &allowed, options, cancel)?;
    Ok(Constrained {
        indices,
        palette,
        columns: grid.columns,
        rows: grid.rows,
        cell: grid.cell,
        cell_colors: allowed,
        attributes: Attributes::ZxSpectrum { attributes },
    })
}

/// C64 hires bitmap: each 8×8 cell shows any 2 of the 16 colors.
pub(super) fn c64_hires(
    input: &[Plane<f32>; 3],
    options: &Options,
    cancel: &CancelToken,
) -> Result<Constrained, Error> {
    let palette = dither_color::Palette::named("c64").expect("built in");
    let coords = palette_coords(&palette, options.space);
    let grid = grid_of(input, [8, 8]);
    let planes = input.each_ref();
    let all: Vec<usize> = (0..16).collect();
    let cells = per_cell(grid.len(), cancel, |i| {
        let samples = grid.pixels(planes, i);
        let (chosen, _) = best_subset(&samples, &coords, &[], &all, 2);
        let order = ranked(&samples, &coords, &chosen);
        let (background, foreground) = (order[0], order[1]);
        (
            vec![foreground as u8, background as u8],
            (foreground << 4 | background) as u8,
        )
    })?;
    let (allowed, screen): (Vec<Vec<u8>>, Vec<u8>) = cells.into_iter().unzip();
    let indices = dither::dither(input, &coords, &grid, &allowed, options, cancel)?;
    Ok(Constrained {
        indices,
        palette,
        columns: grid.columns,
        rows: grid.rows,
        cell: grid.cell,
        cell_colors: allowed,
        attributes: Attributes::C64Hires { screen },
    })
}

/// C64 multicolour bitmap, on an image already at half width: each 4×8 cell shows the shared
/// background and any 3 other colors. The background is the best of the most used colors.
pub(super) fn c64_multicolor(
    input: &[Plane<f32>; 3],
    options: &Options,
    cancel: &CancelToken,
) -> Result<Constrained, Error> {
    let palette = dither_color::Palette::named("c64").expect("built in");
    let coords = palette_coords(&palette, options.space);
    let grid = grid_of(input, [4, 8]);
    let planes = input.each_ref();
    let samples: Vec<Vec<[f32; 3]>> = per_cell(grid.len(), cancel, |i| grid.pixels(planes, i))?;
    let all: Vec<usize> = (0..16).collect();
    let everything: Vec<[f32; 3]> = samples.iter().flatten().copied().collect();
    let trials = ranked(&everything, &coords, &all);
    let mut best: Option<(f64, usize, Vec<Vec<usize>>)> = None;
    for &background in trials.iter().take(BACKGROUND_TRIALS) {
        let cells = per_cell(grid.len(), cancel, |i| {
            let others: Vec<usize> = all.iter().copied().filter(|&c| c != background).collect();
            let candidates: Vec<usize> = ranked(&samples[i], &coords, &others)
                .into_iter()
                .take(MULTICOLOR_CANDIDATES)
                .collect();
            best_subset(&samples[i], &coords, &[background], &candidates, 3)
        })?;
        // Summed in cell order, so the choice is the same on any number of threads.
        let total: f64 = cells.iter().map(|c| c.1).sum();
        if best.as_ref().is_none_or(|b| total < b.0) {
            best = Some((total, background, cells.into_iter().map(|c| c.0).collect()));
        }
    }
    let (_, background, chosen) = best.expect("at least one trial");
    let mut allowed = Vec::with_capacity(grid.len());
    let (mut screen, mut color) = (Vec::with_capacity(grid.len()), Vec::with_capacity(grid.len()));
    for mut colors in chosen {
        // Cells that need fewer colors repeat the background.
        colors.resize(3, background);
        screen.push((colors[0] << 4 | colors[1]) as u8);
        color.push(colors[2] as u8);
        allowed.push([background, colors[0], colors[1], colors[2]].map(|c| c as u8).to_vec());
    }
    let indices = dither::dither(input, &coords, &grid, &allowed, options, cancel)?;
    Ok(Constrained {
        indices,
        palette,
        columns: grid.columns,
        rows: grid.rows,
        cell: grid.cell,
        cell_colors: allowed,
        attributes: Attributes::C64Multicolor {
            background: background as u8,
            screen,
            color,
        },
    })
}
