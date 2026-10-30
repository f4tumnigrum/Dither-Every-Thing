//! Cell-level feedback (§9.4, matcher 5): what a cell got wrong passes to the cells after it, as
//! error diffusion does for pixels, or the cells are offset by a threshold map, as ordered
//! dithering does.

/// One weight of a cell kernel: cell `(col + dx, row + dy)` receives `weight / divisor` of the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tap {
    pub dx: i8,
    pub dy: u8,
    pub weight: u8,
}

const fn tap(dx: i8, dy: u8, weight: u8) -> Tap {
    Tap { dx, dy, weight }
}

/// An error-diffusion kernel over cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellKernel {
    pub name: &'static str,
    pub taps: &'static [Tap],
    pub divisor: u16,
}

/// The kernels offered for cells: the classic pixel kernels, which work the same on a grid of cells.
pub const CELL_KERNELS: &[CellKernel] = &[
    // Floyd & Steinberg, 1976.
    CellKernel {
        name: "floyd-steinberg",
        taps: &[tap(1, 0, 7), tap(-1, 1, 3), tap(0, 1, 5), tap(1, 1, 1)],
        divisor: 16,
    },
    // Atkinson (Apple, 1984): passes on three quarters, which keeps contrast.
    CellKernel {
        name: "atkinson",
        taps: &[
            tap(1, 0, 1),
            tap(2, 0, 1),
            tap(-1, 1, 1),
            tap(0, 1, 1),
            tap(1, 1, 1),
            tap(0, 2, 1),
        ],
        divisor: 8,
    },
    // Jarvis, Judice & Ninke, 1976.
    CellKernel {
        name: "jarvis-judice-ninke",
        taps: &[
            tap(1, 0, 7),
            tap(2, 0, 5),
            tap(-2, 1, 3),
            tap(-1, 1, 5),
            tap(0, 1, 7),
            tap(1, 1, 5),
            tap(2, 1, 3),
            tap(-2, 2, 1),
            tap(-1, 2, 3),
            tap(0, 2, 5),
            tap(1, 2, 3),
            tap(2, 2, 1),
        ],
        divisor: 48,
    },
    // Sierra's two-row "lite" filter (Frankie Sierra, 1990).
    CellKernel {
        name: "sierra-lite",
        taps: &[tap(1, 0, 2), tap(-1, 1, 1), tap(0, 1, 1)],
        divisor: 4,
    },
];

impl CellKernel {
    pub fn by_name(name: &str) -> Option<&'static CellKernel> {
        CELL_KERNELS.iter().find(|k| k.name == name)
    }
}

/// What a cell's residual does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Feedback {
    None,
    /// Spread `amount` of each cell's mean error over the cells after it. `serpentine` runs every
    /// other row right to left.
    Diffuse {
        kernel: &'static CellKernel,
        serpentine: bool,
        amount: f32,
    },
    /// Offset each cell by a Bayer threshold (Bayer, 1973) of `size` (2, 4 or 8) scaled by
    /// `amount`, before matching.
    Ordered {
        size: u32,
        amount: f32,
    },
}

/// The Bayer threshold of cell `(x, y)` for a matrix of `size` (a power of two up to 256), in
/// `-0.5..0.5`.
pub fn bayer(size: u32, x: u32, y: u32) -> f32 {
    let order = size.max(2).next_power_of_two().trailing_zeros().min(8);
    let size = 1u32 << order;
    let (x, y) = (x % size, y % size);
    let rank = (0..order).fold(0u32, |rank, bit| {
        let (xb, yb) = ((x >> bit) & 1, (y >> bit) & 1);
        let digit = ((xb ^ yb) << 1) | yb;
        rank | digit << (2 * (order - 1 - bit))
    });
    (rank as f32 + 0.5) / (size * size) as f32 - 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernels_sum_to_their_divisor_or_less() {
        for k in CELL_KERNELS {
            let sum: u16 = k.taps.iter().map(|t| u16::from(t.weight)).sum();
            assert!(sum <= k.divisor, "{}", k.name);
            assert!(k.taps.iter().all(|t| t.dy > 0 || t.dx > 0));
        }
    }

    #[test]
    fn bayer_thresholds_are_a_permutation() {
        let mut v: Vec<f32> = (0..16).map(|i| bayer(4, i % 4, i / 4)).collect();
        v.sort_by(f32::total_cmp);
        for (i, t) in v.iter().enumerate() {
            assert!((t - ((i as f32 + 0.5) / 16.0 - 0.5)).abs() < 1e-6);
        }
        assert!(bayer(2, 0, 0) < bayer(2, 1, 1));
    }
}
