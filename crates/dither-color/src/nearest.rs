use crate::{Palette, Space};

/// Lanes searched side by side; the palette is padded to a multiple of this.
const LANES: usize = 8;

/// The index of each lane in the first group.
const FIRST: [u32; LANES] = [0, 1, 2, 3, 4, 5, 6, 7];

// The search runs once a pixel, so it is written in plain loops over arrays: `array::map` and
// `array::from_fn` can stay calls, and an array filled with a constant other than 0 is set by one.

/// Squared distances from `c` to a group of palette colors.
#[inline(always)]
fn distances(c: [f32; 3], r: &[f32; LANES], g: &[f32; LANES], b: &[f32; LANES]) -> [f32; LANES] {
    let mut out = [0.0; LANES];
    for j in 0..LANES {
        let (dr, dg, db) = (c[0] - r[j], c[1] - g[j], c[2] - b[j]);
        out[j] = dr * dr + dg * dg + db * db;
    }
    out
}

/// Nearest-color search over a palette, by squared Euclidean distance in a [`Space`].
///
/// Compares with every color, eight at a time from channel-major copies of the palette, which
/// compiles to SIMD. With at most 256 colors this beats a tree for the palettes people use.
#[derive(Debug, Clone)]
pub struct Nearest {
    space: Space,
    coords: Vec<[f32; 3]>,
    /// Each channel of the palette in groups of [`LANES`], padded with infinitely distant colors.
    channels: [Vec<[f32; LANES]>; 3],
}

impl Nearest {
    pub fn new(palette: &Palette, space: Space) -> Self {
        let coords: Vec<[f32; 3]> = palette.colors().iter().map(|c| space.color(c.linear())).collect();
        Self::from_coords(space, coords)
    }

    /// A search over colors already given in `space`, such as cluster centres that are not
    /// palette colors yet.
    ///
    /// # Panics
    /// If `coords` is empty.
    pub fn from_coords(space: Space, coords: Vec<[f32; 3]>) -> Self {
        assert!(!coords.is_empty(), "a search needs a color");
        let channels = [0, 1, 2].map(|c| {
            coords
                .chunks(LANES)
                .map(|group| std::array::from_fn(|j| group.get(j).map_or(f32::INFINITY, |p| p[c])))
                .collect()
        });
        Self {
            space,
            coords,
            channels,
        }
    }

    pub fn space(&self) -> Space {
        self.space
    }

    /// The palette colors in this search's space.
    pub fn coords(&self) -> &[[f32; 3]] {
        &self.coords
    }

    /// The index of the closest color to `c`, given in this search's space. Ties go to the lower
    /// index, exactly as a plain scan from index 0 would. `c` must be finite.
    #[inline(always)]
    pub fn find(&self, c: [f32; 3]) -> usize {
        let [r, g, b] = &self.channels;
        let (Some((r0, r)), Some((g0, g)), Some((b0, b))) = (r.split_first(), g.split_first(), b.split_first()) else {
            unreachable!("a palette has a color");
        };
        // The first group seeds the lanes, rather than an array of infinities.
        let mut best_distance = distances(c, r0, g0, b0);
        let mut best_index = FIRST;
        for (chunk, ((r, g), b)) in (1..).zip(r.iter().zip(g).zip(b)) {
            let distance = distances(c, r, g, b);
            // Masks instead of branches: which color wins is data the CPU cannot predict.
            for j in 0..LANES {
                let mask = 0u32.wrapping_sub(u32::from(distance[j] < best_distance[j]));
                best_index[j] = (best_index[j] & !mask) | ((chunk * LANES + j) as u32 & mask);
                best_distance[j] = best_distance[j].min(distance[j]);
            }
        }
        // Each lane kept its first closest color; take the closest of those, then the lowest index.
        // Distances are never negative, so their bits order like the numbers, and one integer
        // minimum over (distance, index) settles both without a branch. Pairwise, so the minimums
        // run three deep rather than eight.
        let mut key = [0u64; LANES];
        for j in 0..LANES {
            key[j] = u64::from(best_distance[j].to_bits()) << 32 | u64::from(best_index[j]);
        }
        let mut quarters = [0u64; LANES / 2];
        for j in 0..LANES / 2 {
            quarters[j] = key[j].min(key[j + LANES / 2]);
        }
        quarters[0].min(quarters[2]).min(quarters[1].min(quarters[3])) as u32 as usize
    }

    /// The mean distance from each color to its closest other color: a natural size for the
    /// noise that ordered dithering adds before searching.
    pub fn mean_spacing(&self) -> f32 {
        if self.coords.len() < 2 {
            return 1.0;
        }
        let total: f32 = self
            .coords
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let closest = self
                    .coords
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, b)| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2))
                    .fold(f32::INFINITY, f32::min);
                closest.sqrt()
            })
            .sum();
        total / self.coords.len() as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb8;

    /// The search [`Nearest::find`] must agree with.
    fn plain(nearest: &Nearest, c: [f32; 3]) -> usize {
        let mut best = (0, f32::INFINITY);
        for (i, p) in nearest.coords().iter().enumerate() {
            let distance =
                (c[0] - p[0]) * (c[0] - p[0]) + (c[1] - p[1]) * (c[1] - p[1]) + (c[2] - p[2]) * (c[2] - p[2]);
            if distance < best.1 {
                best = (i, distance);
            }
        }
        best.0
    }

    #[test]
    fn finds_exact_colors_and_breaks_ties_low() {
        let palette = Palette::named("pico-8").unwrap();
        for space in Space::ALL {
            let nearest = Nearest::new(&palette, space);
            for (i, c) in palette.colors().iter().enumerate() {
                assert_eq!(nearest.find(space.color(c.linear())), i, "{space:?} {c}");
            }
        }
        let twins = Palette::new(vec![Rgb8::BLACK; 20]).unwrap();
        assert_eq!(Nearest::new(&twins, Space::Linear).find([0.5; 3]), 0);
    }

    #[test]
    fn agrees_with_a_plain_scan() {
        let palettes =
            ["1bit", "gameboy", "cga-1-high", "pico-8", "c64", "websafe"].map(|n| Palette::named(n).unwrap());
        for palette in &palettes {
            for space in Space::ALL {
                let nearest = Nearest::new(palette, space);
                for i in 0..4096u32 {
                    let c = [i % 16, i / 16 % 16, i / 256].map(|v| v as f32 / 15.0 * 1.2 - 0.1);
                    let c = space.color(c);
                    assert_eq!(nearest.find(c), plain(&nearest, c), "{space:?} {c:?}");
                }
            }
        }
    }
}
