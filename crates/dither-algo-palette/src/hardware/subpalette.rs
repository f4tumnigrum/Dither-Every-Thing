//! Modes where cells choose among a few sub-palettes that the whole image shares: NES and Game Boy
//! Color. The sub-palettes come from k-means over the cells, in which a centre is a sub-palette and
//! a cell's distance to it is what the cell costs when shown with it.

use dither_base::{CancelToken, Plane, hash};
use dither_color::{Palette, Rgb8};

use super::cells::{Grid, best_subset, combinations, ranked};
use super::cost::{PairTable, subset};
use super::{Attributes, Constrained, Options, dither, palette_coords, per_cell};
use crate::Error;
use crate::generate::kmeans::{Points, draw, lloyd, pick, seed_centres};

/// Rounds of assigning cells and refitting sub-palettes at most.
const ROUNDS: usize = 8;

/// NES color numbers left out of the search: the blacks after `$0F` (with `$0D`, which can upset
/// televisions) and `$20`, the same white as `$30`.
const NES_SKIP: [usize; 10] = [0x0d, 0x0e, 0x1d, 0x1e, 0x1f, 0x2e, 0x2f, 0x3e, 0x3f, 0x20];

/// How many of a cell's most used colors are tried for its wish, and how many colors a cluster's
/// refit tries.
const NES_CANDIDATES: usize = 8;
const NES_REFIT: usize = 10;

/// A refit scores at most this many of a cluster's cells, evenly spaced in raster order, so large
/// images cost no more per round than small ones.
const NES_REFIT_CELLS: usize = 192;

/// The cells of an image with their samples and how many pixels each sample stands for.
struct Cells {
    grid: Grid,
    samples: Vec<Vec<[f32; 3]>>,
    scale: Vec<f64>,
}

impl Cells {
    fn new(input: &[Plane<f32>; 3], cell: [u32; 2], cancel: &CancelToken) -> Result<Self, Error> {
        let grid = Grid::new(input[0].width(), input[0].height(), cell);
        let planes = input.each_ref();
        let samples = per_cell(grid.len(), cancel, |i| grid.samples(planes, i))?;
        let scale = (0..grid.len())
            .map(|i| {
                let [x0, y0, x1, y1] = grid.bounds(i);
                f64::from((x1 - x0) * (y1 - y0)) / samples[i].len() as f64
            })
            .collect();
        Ok(Self { grid, samples, scale })
    }

    fn len(&self) -> usize {
        self.samples.len()
    }

    /// What cell `i` costs shown with `colors`.
    fn cost(&self, i: usize, colors: &[[f32; 3]]) -> f64 {
        subset(&self.samples[i], colors) * self.scale[i]
    }

    /// The first cheapest of `palettes` for each cell.
    fn assign(&self, palettes: &[Vec<[f32; 3]>], cancel: &CancelToken) -> Result<Vec<usize>, Error> {
        Ok(per_cell(self.len(), cancel, |i| {
            let mut best = (0, f64::INFINITY);
            for (k, colors) in palettes.iter().enumerate() {
                let c = self.cost(i, colors);
                if c < best.1 {
                    best = (k, c);
                }
            }
            best.0
        })?)
    }

    /// k-means++ seeding over cells: the first cell drawn by `start`, each next one with
    /// probability proportional to what it costs under the palettes so far. `palette_of` makes a
    /// cell's own palette.
    fn seed(
        &self,
        k: usize,
        seed: u64,
        start: &[f64],
        palette_of: impl Fn(usize) -> Vec<[f32; 3]>,
    ) -> Vec<Vec<[f32; 3]>> {
        let mut closest = start.to_vec();
        let mut palettes: Vec<Vec<[f32; 3]>> = Vec::with_capacity(k);
        for n in 0..k as u64 {
            let total: f64 = closest.iter().sum();
            let chosen = if total > 0.0 {
                pick(closest.iter().copied(), draw(seed, n) * total)
            } else {
                None
            };
            let Some(chosen) = chosen else {
                // Every cell is shown exactly: repeat a palette.
                let again = palettes.last().cloned().unwrap_or_else(|| palette_of(0));
                palettes.push(again);
                continue;
            };
            let palette = palette_of(chosen);
            for (i, c) in closest.iter_mut().enumerate() {
                *c = c.min(self.cost(i, &palette));
            }
            palettes.push(palette);
        }
        palettes
    }
}

/// NES: a universal background and four sub-palettes of three colors; each 16×16 area uses the
/// background and one sub-palette.
pub(super) fn nes(input: &[Plane<f32>; 3], options: &Options, cancel: &CancelToken) -> Result<Constrained, Error> {
    let palette = Palette::named("nes").expect("built in");
    let coords = palette_coords(&palette, options.space);
    let usable: Vec<usize> = (0..64).filter(|i| !NES_SKIP.contains(i)).collect();
    let cells = Cells::new(input, [16, 16], cancel)?;
    let everything: Vec<[f32; 3]> = cells.samples.iter().flatten().copied().collect();
    let background = ranked(&everything, &coords, &usable)[0];
    let others: Vec<usize> = usable.iter().copied().filter(|&c| c != background).collect();
    // Each cell's own best three colors.
    let wishes: Vec<Vec<usize>> = per_cell(cells.len(), cancel, |i| {
        let candidates: Vec<usize> = ranked(&cells.samples[i], &coords, &others)
            .into_iter()
            .take(NES_CANDIDATES)
            .collect();
        best_subset(&cells.samples[i], &coords, &[background], &candidates, 3).0
    })?;
    let with_background = |colors: &[usize]| -> Vec<[f32; 3]> {
        std::iter::once(background)
            .chain(colors.iter().copied())
            .map(|c| coords[c])
            .collect()
    };
    let start: Vec<f64> = (0..cells.len()).map(|i| cells.cost(i, &[coords[background]])).collect();
    let seeded = cells.seed(4, options.seed, &start, |i| with_background(&wishes[i]));
    // Back from coordinates to color numbers: each seeded palette is some cell's wish.
    let mut subs: Vec<Vec<usize>> = seeded
        .iter()
        .map(|p| {
            (0..cells.len())
                .find(|&i| with_background(&wishes[i]) == *p)
                .map_or_else(Vec::new, |i| wishes[i].clone())
        })
        .collect();
    let mut assignment: Vec<usize> = Vec::new();
    for _ in 0..ROUNDS {
        cancel.check()?;
        let palettes: Vec<Vec<[f32; 3]>> = subs.iter().map(|s| with_background(s)).collect();
        let next = cells.assign(&palettes, cancel)?;
        if next == assignment {
            break;
        }
        assignment = next;
        for (k, sub) in subs.iter_mut().enumerate() {
            let members: Vec<usize> = (0..cells.len()).filter(|&i| assignment[i] == k).collect();
            if !members.is_empty() {
                *sub = refit_nes(&cells, &members, &wishes, sub, background, &coords);
            }
        }
    }
    let palettes: Vec<Vec<[f32; 3]>> = subs.iter().map(|s| with_background(s)).collect();
    let assignment = cells.assign(&palettes, cancel)?;
    let numbers: Vec<[u8; 3]> = subs
        .iter()
        .map(|s| {
            let mut three = [background as u8; 3];
            for (slot, &c) in three.iter_mut().zip(s) {
                *slot = c as u8;
            }
            three
        })
        .collect();
    let allowed: Vec<Vec<u8>> = assignment
        .iter()
        .map(|&k| {
            let mut colors = vec![background as u8];
            colors.extend(numbers[k]);
            colors
        })
        .collect();
    let indices = dither::dither(input, &coords, &cells.grid, &allowed, options, cancel)?;
    Ok(Constrained {
        indices,
        palette,
        columns: cells.grid.columns,
        rows: cells.grid.rows,
        cell: cells.grid.cell,
        cell_colors: allowed,
        attributes: Attributes::Nes {
            background: background as u8,
            palettes: [numbers[0], numbers[1], numbers[2], numbers[3]],
            areas: assignment.iter().map(|&k| k as u8).collect(),
        },
    })
}

/// The three colors that show the cells of a cluster best, tried from the current ones and the
/// colors the cells wish for most. The current colors are among the tries, so the scored cells
/// never cost more after a refit.
fn refit_nes(
    cells: &Cells,
    members: &[usize],
    wishes: &[Vec<usize>],
    current: &[usize],
    background: usize,
    coords: &[[f32; 3]],
) -> Vec<usize> {
    let mut weight = vec![0f64; coords.len()];
    for &i in members {
        for &c in &wishes[i] {
            weight[c] += cells.scale[i] * cells.samples[i].len() as f64;
        }
    }
    let mut candidates: Vec<usize> = current.to_vec();
    let mut by_weight: Vec<usize> = (0..coords.len()).filter(|&c| weight[c] > 0.0).collect();
    by_weight.sort_by(|&a, &b| weight[b].total_cmp(&weight[a]).then(a.cmp(&b)));
    for c in by_weight {
        if candidates.len() >= NES_REFIT {
            break;
        }
        if c != background && !candidates.contains(&c) {
            candidates.push(c);
        }
    }
    let colors: Vec<[f32; 3]> = std::iter::once(background)
        .chain(candidates.iter().copied())
        .map(|c| coords[c])
        .collect();
    let stride = members.len().div_ceil(NES_REFIT_CELLS);
    let scored: Vec<usize> = members.iter().copied().step_by(stride).collect();
    let tables: Vec<PairTable> = scored
        .iter()
        .map(|&i| PairTable::new(&cells.samples[i], &colors))
        .collect();
    let k = 3.min(candidates.len());
    let mut best = (current.to_vec(), f64::INFINITY);
    let mut slots = vec![0usize];
    combinations(candidates.len(), k, |pick| {
        slots.truncate(1);
        slots.extend(pick.iter().map(|&p| p + 1));
        // Summed in raster order.
        let total: f64 = scored
            .iter()
            .zip(&tables)
            .map(|(&i, table)| table.cost(&slots) * cells.scale[i])
            .sum();
        if total < best.1 {
            best = (pick.iter().map(|&p| candidates[p]).collect(), total);
        }
    });
    best.0
}

/// The Game Boy Color's 5-bit channels as 8-bit sRGB, by bit replication.
fn expand5(v: u16) -> u8 {
    let v = (v & 31) as u8;
    v << 3 | v >> 2
}

/// The nearest 15-bit color (red in the low bits, as the machine stores it) to an 8-bit one.
fn rgb555(c: Rgb8) -> u16 {
    let five = |v: u8| ((u16::from(v) * 31 + 127) / 255) & 31;
    five(c.r) | five(c.g) << 5 | five(c.b) << 10
}

fn from_rgb555(v: u16) -> Rgb8 {
    Rgb8::new(expand5(v), expand5(v >> 5), expand5(v >> 10))
}

/// `k` centres for weighted points: k-means++ then Lloyd's algorithm, repeating the last centre
/// when the points have fewer distinct values.
fn means(
    points: &Points,
    k: usize,
    seed: u64,
    start: Option<Vec<[f32; 3]>>,
    cancel: &CancelToken,
) -> Result<Vec<[f32; 3]>, Error> {
    let mut centres = start.unwrap_or_else(|| seed_centres(points, &[], k, seed));
    if centres.is_empty() {
        centres.push(points.coords[0]);
    }
    while centres.len() < k {
        centres.push(centres[centres.len() - 1]);
    }
    lloyd(points, &[], centres, cancel)
}

fn points_of(samples: &[&[[f32; 3]]]) -> Points {
    let coords: Vec<[f32; 3]> = samples.iter().flat_map(|s| s.iter().copied()).collect();
    let weights = vec![1.0; coords.len()];
    Points { coords, weights }
}

/// Game Boy Color: eight palettes of four 15-bit colors; each 8×8 tile uses one.
pub(super) fn gbc(input: &[Plane<f32>; 3], options: &Options, cancel: &CancelToken) -> Result<Constrained, Error> {
    let space = options.space;
    let cells = Cells::new(input, [8, 8], cancel)?;
    let own = |i: usize| -> Vec<[f32; 3]> {
        let points = points_of(&[&cells.samples[i]]);
        means(
            &points,
            4,
            hash::derive(options.seed, i as u64),
            None,
            &CancelToken::never(),
        )
        .unwrap_or_default()
    };
    // Before any palette, a cell costs its spread around its mean.
    let start: Vec<f64> = (0..cells.len())
        .map(|i| {
            let s = &cells.samples[i];
            let n = s.len() as f32;
            let mean: [f32; 3] = std::array::from_fn(|k| s.iter().map(|p| p[k]).sum::<f32>() / n);
            cells.cost(i, &[mean]) + 1e-9
        })
        .collect();
    let mut palettes = cells.seed(8, options.seed, &start, own);
    let mut assignment: Vec<usize> = Vec::new();
    for _ in 0..ROUNDS {
        cancel.check()?;
        let next = cells.assign(&palettes, cancel)?;
        if next == assignment {
            break;
        }
        assignment = next;
        for (k, palette) in palettes.iter_mut().enumerate() {
            let members: Vec<&[[f32; 3]]> = (0..cells.len())
                .filter(|&i| assignment[i] == k)
                .map(|i| cells.samples[i].as_slice())
                .collect();
            if !members.is_empty() {
                *palette = means(&points_of(&members), 4, 0, Some(palette.clone()), cancel)?;
            }
        }
    }
    // To the machine's 15 bits, then once more the best palette for each tile.
    let machine: Vec<[u16; 4]> = palettes
        .iter()
        .map(|p| std::array::from_fn(|j| rgb555(Rgb8::from_linear(space.linear(p[j])))))
        .collect();
    let colors: Vec<Rgb8> = machine.iter().flatten().map(|&v| from_rgb555(v)).collect();
    let palette = Palette::new(colors).expect("32 colors");
    let coords = palette_coords(&palette, space);
    let quantized: Vec<Vec<[f32; 3]>> = coords.chunks(4).map(<[[f32; 3]]>::to_vec).collect();
    let assignment = cells.assign(&quantized, cancel)?;
    let allowed: Vec<Vec<u8>> = assignment
        .iter()
        .map(|&k| (0..4).map(|j| (k * 4 + j) as u8).collect())
        .collect();
    let indices = dither::dither(input, &coords, &cells.grid, &allowed, options, cancel)?;
    Ok(Constrained {
        indices,
        palette,
        columns: cells.grid.columns,
        rows: cells.grid.rows,
        cell: cells.grid.cell,
        cell_colors: allowed,
        attributes: Attributes::GameBoyColor {
            palettes: std::array::from_fn(|k| machine[k]),
            tiles: assignment.iter().map(|&k| k as u8).collect(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb555_round_trips_its_own_colors() {
        for v in 0..32u16 {
            let c = from_rgb555(v | v << 5 | v << 10);
            assert_eq!(rgb555(c), v | v << 5 | v << 10);
        }
        assert_eq!(from_rgb555(0x7fff), Rgb8::WHITE);
        assert_eq!(rgb555(Rgb8::new(255, 0, 0)), 0x001f);
    }
}
