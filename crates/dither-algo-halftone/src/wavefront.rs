//! Wavefront-parallel error diffusion with exactly the serial result.
//!
//! A pixel's value depends on errors from the rows above, so row `y` may quantize a column only once
//! row `y − 1` has passed on everything it owes that column. Rows run side by side on rayon's
//! threads, each a chunk behind the row above, and the shared rows of pending error are atomics.
//!
//! The result is bit for bit the serial one, whatever the thread count, because every float lands
//! in the same order as in the serial scan:
//! - a row adds its share to a cell of a row below only after the row above it has finalized that
//!   column (it waited for that before reading its own cell there), so the shares of rows
//!   `y − D … y − 1` arrive oldest first, as they do serially;
//! - a row reads a cell only after the row above has finalized it, and by the same argument every
//!   row above that.
//!
//! Rows are claimed in order from a counter, and a row only waits for rows claimed before it, which
//! are running, so the scheme cannot deadlock however many threads the pool really has.

#[cfg(not(feature = "parallel"))]
use dither_base::{CancelToken, Cancelled, Plane};

#[cfg(not(feature = "parallel"))]
use crate::{Diffusion, diffusion::Pixels};

/// Rows to run side by side for an image `height` rows tall.
#[cfg(feature = "parallel")]
pub(crate) fn workers(height: u32) -> usize {
    rayon::current_num_threads()
        .min(parallel::MAX_WORKERS)
        .min(height.max(1) as usize)
}

/// Rows to run side by side: one, without threads.
#[cfg(not(feature = "parallel"))]
pub(crate) fn workers(_height: u32) -> usize {
    1
}

/// Without threads rows cannot overlap; the serial scan is the same computation.
#[cfg(not(feature = "parallel"))]
pub(crate) fn run<P: Pixels + Sync, const W: usize, const D: usize>(
    pixels: &P,
    width: u32,
    height: u32,
    d: &Diffusion,
    _workers: usize,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    crate::diffusion::scan_serial(pixels, width, height, d, cancel)
}

#[cfg(feature = "parallel")]
pub(crate) use parallel::run;

#[cfg(feature = "parallel")]
mod parallel {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

    use dither_base::{CancelToken, Cancelled, Plane};

    use crate::Diffusion;
    use crate::diffusion::{Pixels, Row, Weights, Window};
    use crate::quant::{Atomic, Sample, atomics};

    /// Columns quantized between looks at the row above.
    const CHUNK: usize = 64;

    /// The most rows in flight.
    pub(super) const MAX_WORKERS: usize = 16;

    /// What threads share while diffusing one image.
    struct Shop<'a, P, const W: usize, const D: usize> {
        pixels: &'a P,
        weights: Weights<W, D>,
        width: usize,
        height: u32,
        serpentine: bool,
        /// Rows the ring holds: one per row in flight, and the `D` rows below the last of them.
        slots: usize,
        ring: Vec<AtomicU32>,
        /// Per slot, `row << 32 | columns`: how many columns, from the row's starting side, that
        /// row has finished passing error on for; its width when done, one more once its slot is
        /// clear for reuse. Counting rows in the high bits makes stale values from a slot's previous
        /// row read as "not yet".
        progress: Vec<AtomicU64>,
        next: AtomicU32,
        stop: AtomicBool,
        rows: Vec<Mutex<&'a mut [u8]>>,
        cancel: &'a CancelToken,
    }

    /// Stops every thread if one panics, so none waits forever on a row that will not come.
    struct StopOnPanic<'a>(&'a AtomicBool);

    impl Drop for StopOnPanic<'_> {
        fn drop(&mut self) {
            if std::thread::panicking() {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }

    impl<P: Pixels + Sync, const W: usize, const D: usize> Shop<'_, P, W, D> {
        fn mark(row: u32, columns: usize) -> u64 {
            u64::from(row) << 32 | columns as u64
        }

        fn publish(&self, row: u32, columns: usize) {
            self.progress[row as usize % self.slots].store(Self::mark(row, columns), Ordering::Release);
        }

        /// Waits until `row` has reached `columns`. False if the work was stopped.
        fn wait(&self, row: u32, columns: usize) -> bool {
            let target = Self::mark(row, columns);
            let slot = &self.progress[row as usize % self.slots];
            let mut spins = 0u32;
            loop {
                if slot.load(Ordering::Acquire) >= target {
                    return true;
                }
                if self.stop.load(Ordering::Relaxed) {
                    return false;
                }
                spins += 1;
                if spins < 128 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        }

        fn reverse(&self, y: u32) -> bool {
            self.serpentine && y % 2 == 1
        }

        fn work(&self) {
            let _guard = StopOnPanic(&self.stop);
            loop {
                if self.stop.load(Ordering::Relaxed) {
                    return;
                }
                let y = self.next.fetch_add(1, Ordering::Relaxed);
                if y >= self.height {
                    return;
                }
                if (y as usize).is_multiple_of(16) && self.cancel.is_cancelled() {
                    self.stop.store(true, Ordering::Relaxed);
                    return;
                }
                // The slot this row's lowest neighbours write into was last used `slots` rows up.
                let reuse = (self.slots - D) as u32;
                if y >= reuse && !self.wait(y - reuse, self.width + 1) {
                    return;
                }
                let ok = if self.reverse(y) {
                    self.row::<true>(y)
                } else {
                    self.row::<false>(y)
                };
                if !ok {
                    return;
                }
            }
        }

        /// Runs row `y`. False if the work was stopped.
        fn row<const REVERSE: bool>(&self, y: u32) -> bool {
            let width = self.width;
            let row = Row {
                y,
                width,
                slots: self.slots,
            };
            let mut ring = Atomic(&self.ring);
            let mut dst = self.rows[y as usize].lock().unwrap_or_else(|e| e.into_inner());
            let same_way = y == 0 || self.reverse(y - 1) == REVERSE;
            let mut window = Window::<P::S, W, D>::EMPTY;
            let mut start = 0;
            while start < width {
                let end = (start + CHUNK).min(width);
                // The row above must be done with every column of this chunk. Going the other way,
                // the first column of the chunk is the last it reaches.
                let need = if same_way { end } else { width - start };
                if y > 0 && !self.wait(y - 1, need) {
                    return false;
                }
                window = row.steps::<P, _, W, D, REVERSE>(
                    self.pixels,
                    &mut dst,
                    &mut ring,
                    &self.weights,
                    window,
                    start..end,
                );
                if end < width {
                    self.publish(y, end.saturating_sub(W / 2));
                }
                start = end;
            }
            row.flush::<P::S, _, W, D, REVERSE>(&mut ring, &window);
            self.publish(y, width);
            row.clear::<P::S, _>(&mut ring);
            // Rows retire in order, so a retired row means every slot above it is free.
            if y > 0 && !self.wait(y - 1, width + 1) {
                return false;
            }
            self.publish(y, width + 1);
            true
        }
    }

    pub(crate) fn run<P: Pixels + Sync, const W: usize, const D: usize>(
        pixels: &P,
        width: u32,
        height: u32,
        d: &Diffusion,
        workers: usize,
        cancel: &CancelToken,
    ) -> Result<Plane<u8>, Cancelled> {
        cancel.check()?;
        let mut out = Plane::new(width, height, 0u8);
        if width == 0 || height == 0 {
            return Ok(out);
        }
        let workers = workers.clamp(1, MAX_WORKERS);
        let slots = workers + D + 1;
        let lanes = P::S::LANES;
        let shop = Shop {
            pixels,
            weights: Weights::<W, D>::new(d),
            width: width as usize,
            height,
            serpentine: d.serpentine,
            slots,
            ring: atomics(slots * width as usize * lanes),
            progress: (0..slots).map(|_| AtomicU64::new(0)).collect(),
            next: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            rows: out.rows_mut().map(Mutex::new).collect(),
            cancel,
        };
        rayon::scope(|s| {
            for _ in 1..workers {
                s.spawn(|_| shop.work());
            }
            shop.work();
        });
        let stopped = shop.stop.load(Ordering::Relaxed);
        drop(shop);
        if stopped {
            return Err(Cancelled);
        }
        Ok(out)
    }
}
