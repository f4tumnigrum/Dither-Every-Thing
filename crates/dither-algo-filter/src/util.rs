//! Pieces the filters share: banded loops that fill planes, clamped indexing and padded rows.

use dither_base::par::for_each_band_zip;
use dither_base::{CancelToken, Cancelled, Plane};

/// `i` clamped to `0..n`, so reads past an edge repeat the border sample. `n` must not be 0.
#[inline]
pub(crate) fn clamp(i: isize, n: usize) -> usize {
    i.clamp(0, n as isize - 1) as usize
}

/// A `width × height` plane whose bands of `rows` rows `f(first_row, band)` fills, in parallel.
/// Bands have fixed boundaries, so the result never depends on the number of threads.
pub(crate) fn bands(width: u32, height: u32, rows: usize, f: impl Fn(usize, &mut [f32]) + Sync + Send) -> Plane<f32> {
    let mut out = Plane::new(width, height, 0.0f32);
    for_each_band_zip([out.as_mut_slice()], width as usize, rows, |first, [band]| {
        f(first, band);
    });
    out
}

/// [`bands`] that skips the remaining bands once `cancel` is set, checked before each band.
pub(crate) fn try_bands(
    width: u32,
    height: u32,
    rows: usize,
    cancel: &CancelToken,
    f: impl Fn(usize, &mut [f32]) + Sync + Send,
) -> Result<Plane<f32>, Cancelled> {
    let out = bands(width, height, rows, |first, band| {
        if !cancel.is_cancelled() {
            f(first, band);
        }
    });
    cancel.check()?;
    Ok(out)
}

/// `channels` planes filled together. Each row of a band holds the rows of every channel one after
/// another: `channels × width` samples.
pub(crate) fn try_bands_stacked(
    channels: usize,
    width: u32,
    height: u32,
    rows: usize,
    cancel: &CancelToken,
    f: impl Fn(usize, &mut [f32]) + Sync + Send,
) -> Result<Vec<Plane<f32>>, Cancelled> {
    let stacked_width = u32::try_from(channels * width as usize).expect("plane too wide");
    let stacked = try_bands(stacked_width, height, rows, cancel, f)?;
    Ok(split(&stacked, channels, width))
}

/// The planes of a stacked plane from [`try_bands_stacked`].
fn split(stacked: &Plane<f32>, channels: usize, width: u32) -> Vec<Plane<f32>> {
    let w = width as usize;
    (0..channels)
        .map(|c| {
            let mut data = Vec::with_capacity(w * stacked.height() as usize);
            for row in stacked.rows() {
                data.extend_from_slice(&row[c * w..][..w]);
            }
            Plane::from_vec(width, stacked.height(), data).expect("sizes match")
        })
        .collect()
}

/// Writes `row` into `out` with `pad` repeats of its end samples on each side.
pub(crate) fn pad_row(row: &[f32], pad: usize, out: &mut [f32]) {
    let w = row.len();
    out[..pad].fill(row[0]);
    out[pad..pad + w].copy_from_slice(row);
    out[pad + w..pad + w + pad].fill(row[w - 1]);
}

/// A plane from two of the same size, sample by sample.
pub(crate) fn zip(a: &Plane<f32>, b: &Plane<f32>, f: impl Fn(f32, f32) -> f32) -> Plane<f32> {
    assert_eq!(
        (a.width(), a.height()),
        (b.width(), b.height()),
        "planes of different sizes"
    );
    let data = a.as_slice().iter().zip(b.as_slice()).map(|(&a, &b)| f(a, b)).collect();
    Plane::from_vec(a.width(), a.height(), data).expect("same size")
}

/// Clones of `planes`, for filters that leave their input alone.
pub(crate) fn cloned(planes: &[&Plane<f32>]) -> Vec<Plane<f32>> {
    planes.iter().map(|p| (*p).clone()).collect()
}

/// Checks that `planes` are 1 to 4 planes of one size and returns that size.
///
/// # Panics
/// If they are not.
pub(crate) fn same_size(planes: &[&Plane<f32>]) -> (u32, u32) {
    assert!(
        (1..=4).contains(&planes.len()),
        "{} planes; expected 1 to 4",
        planes.len()
    );
    let size = (planes[0].width(), planes[0].height());
    assert!(
        planes.iter().all(|p| (p.width(), p.height()) == size),
        "planes of different sizes"
    );
    size
}

#[cfg(test)]
pub(crate) mod testing {
    use dither_base::Plane;

    /// Runs `work` on a rayon pool of `threads` threads.
    pub fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> T {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("a pool")
            .install(work)
    }

    /// A deterministic test picture: gradients, a disc and hashed noise.
    pub fn picture(width: u32, height: u32, seed: u64) -> Plane<f32> {
        Plane::from_fn(width, height, |x, y| {
            let noise = dither_base::hash::to_unit(dither_base::hash::coord(seed, x, y, 0));
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let disc = if (u - 0.5).powi(2) + (v - 0.5).powi(2) < 0.08 {
                0.4
            } else {
                0.0
            };
            (0.2 * u + 0.3 * v + disc + 0.15 * noise).clamp(0.0, 1.0)
        })
    }

    pub fn max_difference(a: &Plane<f32>, b: &Plane<f32>) -> f32 {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        a.as_slice()
            .iter()
            .zip(b.as_slice())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    }
}
