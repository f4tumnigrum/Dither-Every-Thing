//! Loops over bands of rows that run in parallel when the `parallel` feature is on.
//!
//! Bands have a fixed height, so how work splits never depends on the number of threads. Work that
//! combines results across bands must still combine them in band order.

/// Rows per band, unless a caller picks its own.
pub const BAND_ROWS: usize = 16;

/// Calls `f(first_row, band)` for each band of `rows_per_band` rows of `width` elements in `data`.
/// The last band may be shorter. Stops at the first error.
pub fn try_for_each_band<T, E, F>(data: &mut [T], width: usize, rows_per_band: usize, f: F) -> Result<(), E>
where
    T: Send,
    E: Send,
    F: Fn(usize, &mut [T]) -> Result<(), E> + Sync + Send,
{
    let chunk = width * rows_per_band.max(1);
    if chunk == 0 {
        return Ok(());
    }
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        data.par_chunks_mut(chunk)
            .enumerate()
            .try_for_each(|(i, band)| f(i * rows_per_band, band))
    }
    #[cfg(not(feature = "parallel"))]
    {
        data.chunks_mut(chunk)
            .enumerate()
            .try_for_each(|(i, band)| f(i * rows_per_band, band))
    }
}

/// [`try_for_each_band`] over `N` slices of the same length at once: `f(first_row, bands)` gets the
/// same rows of each.
///
/// # Panics
/// If the slices differ in length.
pub fn for_each_band_zip<T, F, const N: usize>(data: [&mut [T]; N], width: usize, rows_per_band: usize, f: F)
where
    T: Send,
    F: Fn(usize, [&mut [T]; N]) + Sync + Send,
{
    let chunk = width * rows_per_band.max(1);
    let len = data.first().map_or(0, |d| d.len());
    assert!(data.iter().all(|d| d.len() == len), "slices of different lengths");
    if chunk == 0 || len == 0 {
        return;
    }
    let mut chunks = data.map(|d| d.chunks_mut(chunk));
    let mut bands = Vec::with_capacity(len.div_ceil(chunk));
    while let Some(first) = chunks[0].next() {
        let mut first = Some(first);
        bands.push(std::array::from_fn::<_, N, _>(|i| {
            if i == 0 {
                first.take().expect("taken once")
            } else {
                chunks[i].next().expect("same length")
            }
        }));
    }
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        bands
            .into_par_iter()
            .enumerate()
            .for_each(|(i, band)| f(i * rows_per_band, band));
    }
    #[cfg(not(feature = "parallel"))]
    {
        bands
            .into_iter()
            .enumerate()
            .for_each(|(i, band)| f(i * rows_per_band, band));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_every_row_once() {
        let width = 5;
        let mut data = vec![0u32; width * 37];
        try_for_each_band(&mut data, width, 8, |first, band| {
            for (i, row) in band.chunks_mut(width).enumerate() {
                row.fill((first + i) as u32 + 1);
            }
            Ok::<(), ()>(())
        })
        .unwrap();
        for (y, row) in data.chunks(width).enumerate() {
            assert!(row.iter().all(|&v| v == y as u32 + 1));
        }
    }

    #[test]
    fn zipped_bands_line_up() {
        let width = 3;
        let (mut a, mut b) = (vec![0u32; width * 21], vec![0u32; width * 21]);
        for_each_band_zip([&mut a, &mut b], width, 4, |first, [a, b]| {
            assert_eq!(a.len(), b.len());
            for (i, (a, b)) in a.chunks_mut(width).zip(b.chunks_mut(width)).enumerate() {
                a.fill((first + i) as u32);
                b.fill((first + i) as u32 * 2);
            }
        });
        for y in 0..21 {
            assert_eq!(a[y * width], y as u32);
            assert_eq!(b[y * width + 2], y as u32 * 2);
        }
    }
}
