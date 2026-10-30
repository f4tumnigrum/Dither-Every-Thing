//! Pattern dithering: the image in cells, each drawn with one of `n` tiles chosen by the cell's
//! tone. The tiles are the alphabet of the symbol quantizer (design §9.5): their mean tones form a
//! ramp, and any tone method picks a tile per cell, so the feedback is none (nearest), ordered (a
//! map over cells) or error diffusion between cells.

use dither_base::{CancelToken, Plane};

use crate::{Error, Matrix, Method, Quantize, ToneRamp, dither};

/// Tiles of one size, as tones `0..=1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Patterns {
    width: u32,
    height: u32,
    tiles: Vec<Vec<f32>>,
}

impl Patterns {
    /// Tiles of `width × height` tones, row by row. `None` if there are none, more than 256, or
    /// any is the wrong size.
    pub fn new(width: u32, height: u32, tiles: Vec<Vec<f32>>) -> Option<Self> {
        let size = width as usize * height as usize;
        let ok = size > 0 && (1..=256).contains(&tiles.len()) && tiles.iter().all(|t| t.len() == size);
        ok.then_some(Self { width, height, tiles })
    }

    /// `levels` tiles from a threshold matrix: tile `k` lights the cells whose threshold is below
    /// `k / (levels − 1)`, from all dark to all light. A Bayer matrix of `n` cells with `n + 1`
    /// levels gives every pattern it has; a clustered-dot matrix gives growing dots.
    ///
    /// # Panics
    /// Unless `2 <= levels <= 256`.
    pub fn from_matrix(matrix: &Matrix, levels: usize) -> Self {
        assert!((2..=256).contains(&levels), "{levels} levels");
        let steps = (levels - 1) as u64;
        let tiles = (0..levels as u64)
            .map(|k| {
                matrix
                    .thresholds()
                    .iter()
                    .map(|&t| if u64::from(t) * steps < k * 65536 { 1.0 } else { 0.0 })
                    .collect()
            })
            .collect();
        Self {
            width: matrix.width(),
            height: matrix.height(),
            tiles,
        }
    }

    /// `count` tiles side by side in a strip of tones, each `strip.width() / count` wide: a
    /// user's hand-drawn patterns. `None` if the strip does not divide into `count` tiles.
    pub fn from_strip(strip: &Plane<f32>, count: u32) -> Option<Self> {
        if count == 0 || !strip.width().is_multiple_of(count) || strip.height() == 0 {
            return None;
        }
        let width = strip.width() / count;
        let tiles = (0..count)
            .map(|k| {
                (0..strip.height())
                    .flat_map(|y| (0..width).map(move |x| (k * width + x, y)))
                    .map(|(x, y)| strip.get(x, y).clamp(0.0, 1.0))
                    .collect()
            })
            .collect();
        Self::new(width, strip.height(), tiles)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    /// Always false: there is at least one tile.
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// Draws `input` in cells of the patterns' size, each with the tile whose mean tone (once drawn
/// with `ramp`) `feedback` picks for the cell's mean. Cells start at the input's top-left; cells cut
/// by the right and bottom edges show the top-left of their tile.
pub fn pattern(
    input: &Plane<f32>,
    patterns: &Patterns,
    ramp: &ToneRamp,
    feedback: &Method,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    let (w, h) = (input.width(), input.height());
    let (tw, th) = (patterns.width, patterns.height);
    // Each tile pixel as a level of the ramp, and each tile's mean tone as drawn.
    let drawn: Vec<Vec<usize>> = patterns
        .tiles
        .iter()
        .map(|tile| tile.iter().map(|&t| ramp.nearest(t)).collect())
        .collect();
    let means: Vec<f32> = drawn
        .iter()
        .map(|tile| (tile.iter().map(|&l| f64::from(ramp.tone(l))).sum::<f64>() / tile.len() as f64) as f32)
        .collect();
    let tiles = ToneRamp::from_tones(&means);
    // Cell means, summed in a fixed order.
    let (cw, ch) = (w.div_ceil(tw), h.div_ceil(th));
    let mut cells = Plane::new(cw, ch, 0f32);
    for cy in 0..ch {
        cancel.check()?;
        for cx in 0..cw {
            let (x0, y0) = (cx * tw, cy * th);
            let (x1, y1) = ((x0 + tw).min(w), (y0 + th).min(h));
            let mut sum = 0f64;
            for y in y0..y1 {
                sum += input.row(y)[x0 as usize..x1 as usize]
                    .iter()
                    .map(|&v| f64::from(v))
                    .sum::<f64>();
            }
            cells.set(cx, cy, (sum / f64::from((x1 - x0) * (y1 - y0))) as f32);
        }
    }
    let chosen = dither(
        Quantize::Tone {
            input: &cells,
            ramp: &tiles,
        },
        feedback,
        [0, 0],
        cancel,
    )?;
    let mut out = Plane::new(w, h, 0u8);
    for y in 0..h {
        let (cy, ty) = (y / th, y % th);
        let row = out.row_mut(y);
        for (x, o) in row.iter_mut().enumerate() {
            let x = x as u32;
            let tile = &drawn[usize::from(chosen.get(x / tw, cy))];
            *o = ramp.palette_index(tile[(ty * tw + x % tw) as usize]);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Diffusion, KERNELS, Map};
    use dither_color::{Palette, Space};

    fn nearest() -> Method {
        Method::Ordered {
            map: Map::Constant(32768),
            spread: None,
        }
    }

    #[test]
    fn bayer_tiles_count_up_by_one() {
        let patterns = Patterns::from_matrix(&Matrix::bayer(2), 17);
        assert_eq!(patterns.len(), 17);
        for (k, tile) in patterns.tiles.iter().enumerate() {
            assert_eq!(tile.iter().filter(|&&t| t > 0.5).count(), k);
        }
    }

    #[test]
    fn cells_take_the_tile_of_their_tone() {
        let patterns = Patterns::from_matrix(&Matrix::bayer(2), 17);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let input = Plane::from_fn(16, 4, |x, _| if x < 8 { 0.25 } else { 0.75 });
        let out = pattern(&input, &patterns, &ramp, &nearest(), &CancelToken::never()).unwrap();
        let lit = |x0: u32| {
            (x0..x0 + 4)
                .flat_map(|x| (0..4).map(move |y| (x, y)))
                .filter(|&(x, y)| out.get(x, y) == 1)
                .count()
        };
        assert_eq!([lit(0), lit(4), lit(8), lit(12)], [4, 4, 12, 12]);
    }

    #[test]
    fn diffusion_between_cells_keeps_the_tone() {
        let patterns = Patterns::from_matrix(&Matrix::clustered(4, crate::Spot::Round), 5);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let input = Plane::new(64, 64, 0.3f32);
        let d = Method::Diffusion(Diffusion::new(&KERNELS[0]));
        let out = pattern(&input, &patterns, &ramp, &d, &CancelToken::never()).unwrap();
        let mean = out.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
        assert!((mean - 0.3).abs() < 0.01, "{mean}");
        // Only the five patterns' tiles appear, whole.
        let plain = pattern(&input, &patterns, &ramp, &nearest(), &CancelToken::never()).unwrap();
        let mean_plain = plain.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
        assert!((mean_plain - 0.25).abs() < 1e-6, "{mean_plain}");
    }

    #[test]
    fn strips_split_into_tiles() {
        let strip = Plane::from_fn(6, 2, |x, _| (x / 2) as f32 / 2.0);
        let patterns = Patterns::from_strip(&strip, 3).unwrap();
        assert_eq!((patterns.width(), patterns.height(), patterns.len()), (2, 2, 3));
        assert_eq!(patterns.tiles[1], vec![0.5; 4]);
        assert!(Patterns::from_strip(&strip, 4).is_none());
    }

    #[test]
    fn edges_cut_their_cells() {
        let patterns = Patterns::from_matrix(&Matrix::bayer(2), 17);
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let input = Plane::new(6, 5, 0.5f32);
        let out = pattern(&input, &patterns, &ramp, &nearest(), &CancelToken::never()).unwrap();
        assert_eq!((out.width(), out.height()), (6, 5));
        let whole = pattern(
            &Plane::new(8, 8, 0.5f32),
            &patterns,
            &ramp,
            &nearest(),
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(out, whole.crop(dither_base::Rect::new(0, 0, 6, 5)));
    }
}
