use std::ops::Range;

use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::Nearest;

use crate::quant::{Colors, EdgeShift, MapShift, Quantizer, Ring, Sample, Shift, Tones, Tones2};
use crate::{Kernel, Mask, ToneRamp};

/// Error diffusion: quantize pixels in scan order and pass each one's error to pixels still to come.
///
/// Each pixel waits for the error of the one before it, so a serpentine scan is one long chain.
/// Raster scans let rows overlap: [`Schedule::Wavefront`] runs several rows at once, each a few
/// pixels behind the row above, with the same result bit for bit. Memory beyond the input and
/// output is a few rows of errors.
#[derive(Debug, Clone, PartialEq)]
pub struct Diffusion {
    pub kernel: Kernel,
    /// Alternate the direction of every other row, which breaks up the diagonal "worms".
    pub serpentine: bool,
    /// Scales the error passed on. Below 1 gives flatter, cleaner fills.
    pub strength: f32,
    /// The most error any pixel passes on, to stop runaway errors in large flat areas.
    pub clamp: Option<f32>,
    /// What moves the threshold, if anything.
    pub modulation: Modulation,
}

/// Threshold modulation for error diffusion. The error is always measured from the pixel's value,
/// so modulation changes which colors win but keeps the average tone.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Modulation {
    #[default]
    None,
    /// Moves each decision by the threshold of a map at the pixel, up to `amount` palette steps
    /// from one extreme to the other: blue or white noise breaks up worms and the regular patterns
    /// of mid-tones, a hybrid of error diffusion and ordered dithering.
    Map { map: Mask, amount: f32 },
    /// An input-dependent threshold (Eschbach & Knox, 1991), which sharpens edges by `amount`
    /// (0 for none, 1 for about twice the input's contrast at the decision).
    EdgeEnhance { amount: f32 },
}

impl Diffusion {
    pub fn new(kernel: &Kernel) -> Self {
        Self {
            kernel: kernel.clone(),
            serpentine: true,
            strength: 1.0,
            clamp: None,
            modulation: Modulation::None,
        }
    }
}

/// How error diffusion uses threads. Every choice gives the same result, bit for bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Schedule {
    /// The wavefront for raster scans of large images when there are threads to spare, else one
    /// thread.
    #[default]
    Auto,
    Serial,
    /// Rows side by side on the current rayon pool. A serpentine scan gains nothing: each reversed
    /// row starts where the row above ended.
    Wavefront,
}

const CHECK_ROWS: usize = 16;

/// How a scan turns a pixel's value into an index and an error.
pub(crate) trait Pixels {
    type S: Sample;
    /// Sample `x` of row `y`.
    fn input(&self, x: usize, y: u32) -> Self::S;
    /// The palette index for `value` at `(x, y)`, and the error left over.
    fn quantize(&self, value: Self::S, x: usize, y: u32) -> (u8, Self::S);
}

/// The nearest palette value wins.
pub(crate) struct Plain<Q>(pub Q);

impl<Q: Quantizer> Pixels for Plain<Q> {
    type S = Q::S;
    #[inline(always)]
    fn input(&self, x: usize, y: u32) -> Q::S {
        self.0.input(x, y)
    }
    #[inline(always)]
    fn quantize(&self, value: Q::S, _x: usize, _y: u32) -> (u8, Q::S) {
        let (index, c) = self.0.pick(value);
        (index, value.sub(c))
    }
}

/// The palette value nearest to the value moved by a [`Shift`] wins; the error is from the value.
pub(crate) struct Shifted<Q, F>(pub Q, pub F);

impl<Q: Quantizer, F: Shift> Pixels for Shifted<Q, F> {
    type S = Q::S;
    #[inline(always)]
    fn input(&self, x: usize, y: u32) -> Q::S {
        self.0.input(x, y)
    }
    #[inline(always)]
    fn quantize(&self, value: Q::S, x: usize, y: u32) -> (u8, Q::S) {
        let (index, c) = self.0.pick(value.add(self.1.shift(&self.0, x, y)));
        (index, value.sub(c))
    }
}

/// Window shapes `(W, D)`: `W = 2·reach + 1` columns and `D` rows below. A kernel runs in the
/// first shape that holds it; the last holds any valid kernel.
const SHAPES: [(usize, usize); 5] = [(3, 1), (5, 1), (5, 2), (7, 3), (17, 8)];

/// The kernel's weights, laid out for sliding windows of pending error.
///
/// Error bound for a pixel rides in registers until every weight that lands on it has been added:
/// `same[k]` weighs the pixel `k` ahead on this row, `below[r][k]` the pixel `k − W/2` ahead on row
/// `r + 1` below. Each pixel then costs one store per row below however many weights the kernel
/// has, and the error for the next pixel never touches memory. Windows count in scan order, so
/// right-to-left rows need no mirrored weights. Unused slots weigh 0, which leaves every sum
/// unchanged, so the shape a kernel runs in never shows in the result.
pub(crate) struct Weights<const W: usize, const D: usize> {
    same: [f32; W],
    below: [[f32; W]; D],
    limit: Option<f32>,
}

impl<const W: usize, const D: usize> Weights<W, D> {
    pub fn new(d: &Diffusion) -> Self {
        let reach = (W / 2) as isize;
        let scale = d.strength / f32::from(d.kernel.divisor());
        let mut same = [0.0; W];
        let mut below = [[0.0; W]; D];
        for t in d.kernel.taps() {
            let weight = f32::from(t.weight) * scale;
            if t.dy == 0 {
                same[t.dx as usize] += weight;
            } else {
                below[usize::from(t.dy) - 1][(isize::from(t.dx) + reach) as usize] += weight;
            }
        }
        Self {
            same,
            below,
            limit: d.clamp.map(f32::abs),
        }
    }
}

/// Runs `f` with the window shape that holds `d`'s kernel.
macro_rules! with_shape {
    ($d:expr, $f:ident, $($arg:expr),*) => {{
        let (reach_x, reach_y) = ($d.kernel.reach_x(), $d.kernel.reach_y());
        let shape = SHAPES.into_iter().find(|&(w, rows)| reach_x <= w / 2 && reach_y <= rows);
        match shape.expect("kernels reach at most 8") {
            (3, 1) => $f::<_, 3, 1>($($arg),*),
            (5, 1) => $f::<_, 5, 1>($($arg),*),
            (5, 2) => $f::<_, 5, 2>($($arg),*),
            (7, 3) => $f::<_, 7, 3>($($arg),*),
            _ => $f::<_, 17, 8>($($arg),*),
        }
    }};
}

/// Diffuses on one thread. For pixels that keep state between calls, which cannot be shared.
pub(crate) fn scan_serial<P: Pixels>(
    pixels: &P,
    width: u32,
    height: u32,
    d: &Diffusion,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    with_shape!(d, scan_in, pixels, width, height, d, cancel)
}

/// Diffuses on one thread or as a wavefront, as `schedule` says.
pub(crate) fn scan<P: Pixels + Sync>(
    pixels: &P,
    width: u32,
    height: u32,
    d: &Diffusion,
    schedule: Schedule,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let workers = match schedule {
        Schedule::Serial => 1,
        Schedule::Wavefront => crate::wavefront::workers(height),
        Schedule::Auto => {
            let large = width >= 128 && height >= 32 && u64::from(width) * u64::from(height) >= 1 << 17;
            if !d.serpentine && large {
                crate::wavefront::workers(height)
            } else {
                1
            }
        }
    };
    if workers <= 1 && schedule != Schedule::Wavefront {
        return scan_serial(pixels, width, height, d, cancel);
    }
    with_shape!(d, wavefront_in, pixels, width, height, d, workers, cancel)
}

fn wavefront_in<P: Pixels + Sync, const W: usize, const D: usize>(
    pixels: &P,
    width: u32,
    height: u32,
    d: &Diffusion,
    workers: usize,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    crate::wavefront::run::<P, W, D>(pixels, width, height, d, workers, cancel)
}

fn scan_in<P: Pixels, const W: usize, const D: usize>(
    pixels: &P,
    width: u32,
    height: u32,
    d: &Diffusion,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let weights = Weights::<W, D>::new(d);
    let row_len = width as usize * P::S::LANES;
    let mut ring = vec![0f32; row_len * (D + 1)];
    let mut out = Plane::new(width, height, 0u8);
    for y in 0..height {
        if (y as usize).is_multiple_of(CHECK_ROWS) {
            cancel.check()?;
        }
        let row = Row {
            y,
            width: width as usize,
            slots: D + 1,
        };
        let dst = out.row_mut(y);
        if d.serpentine && y % 2 == 1 {
            row.run::<P, _, W, D, true>(pixels, dst, &mut ring[..], &weights);
        } else {
            row.run::<P, _, W, D, false>(pixels, dst, &mut ring[..], &weights);
        }
    }
    Ok(out)
}

/// Error waiting to be added: on this row, and on each row below.
#[derive(Clone, Copy)]
pub(crate) struct Window<S, const W: usize, const D: usize> {
    same: [S; W],
    carry: S,
    below: [[S; W]; D],
}

impl<S: Sample, const W: usize, const D: usize> Window<S, W, D> {
    pub const EMPTY: Self = Self {
        same: [S::ZERO; W],
        carry: S::ZERO,
        below: [[S::ZERO; W]; D],
    };
}

pub(crate) struct Row {
    pub y: u32,
    pub width: usize,
    /// Rows the ring holds.
    pub slots: usize,
}

impl Row {
    /// Where row `y + r` starts in the ring, in samples.
    #[inline(always)]
    fn slot(&self, r: usize) -> usize {
        ((self.y as usize + r) % self.slots) * self.width
    }

    #[inline(always)]
    fn run<P: Pixels, R: Ring + ?Sized, const W: usize, const D: usize, const REVERSE: bool>(
        &self,
        pixels: &P,
        dst: &mut [u8],
        ring: &mut R,
        w: &Weights<W, D>,
    ) {
        let window = self.steps::<P, R, W, D, REVERSE>(pixels, dst, ring, w, Window::EMPTY, 0..self.width);
        self.flush::<P::S, R, W, D, REVERSE>(ring, &window);
        self.clear::<P::S, R>(ring);
    }

    /// Quantizes the pixels at scan positions `range` (counted from the row's starting side).
    #[inline(always)]
    pub fn steps<P: Pixels, R: Ring + ?Sized, const W: usize, const D: usize, const REVERSE: bool>(
        &self,
        pixels: &P,
        dst: &mut [u8],
        ring: &mut R,
        w: &Weights<W, D>,
        window: Window<P::S, W, D>,
        range: Range<usize>,
    ) -> Window<P::S, W, D> {
        let width = self.width;
        let reach = W / 2;
        let column = |i: usize| if REVERSE { width - 1 - i } else { i };
        let current = self.slot(0);
        let slots: [usize; D] = std::array::from_fn(|r| self.slot(r + 1));
        // `same[k]` holds error bound `k` pixels ahead from all but the latest pixel, whose share for
        // the next pixel waits in `carry` and joins last: the one addition between a pixel's error
        // and the next pixel's value.
        let Window {
            mut same,
            mut carry,
            mut below,
        } = window;
        for i in range {
            let x = column(i);
            let value = pixels
                .input(x, self.y)
                .add(P::S::load(ring, current + x))
                .add(same[0])
                .add(carry);
            let (index, error) = pixels.quantize(value, x, self.y);
            dst[x] = index;
            let e = match w.limit {
                Some(limit) => error.clamped(limit),
                None => error,
            };
            carry = e.scaled(w.same[1]);
            for k in 0..W - 1 {
                same[k] = if k == 0 {
                    same[1]
                } else {
                    same[k + 1].add(e.scaled(w.same[k + 1]))
                };
            }
            same[W - 1] = P::S::ZERO;
            for r in 0..D {
                let done = below[r][0].add(e.scaled(w.below[r][0]));
                for k in 0..W - 1 {
                    below[r][k] = below[r][k + 1].add(e.scaled(w.below[r][k + 1]));
                }
                below[r][W - 1] = P::S::ZERO;
                if i >= reach {
                    done.add_to(ring, slots[r] + column(i - reach));
                }
            }
        }
        Window { same, carry, below }
    }

    /// Adds what the window still holds for the last `reach` pixels of each row below.
    pub fn flush<S: Sample, R: Ring + ?Sized, const W: usize, const D: usize, const REVERSE: bool>(
        &self,
        ring: &mut R,
        window: &Window<S, W, D>,
    ) {
        let width = self.width;
        let reach = W / 2;
        let column = |i: usize| if REVERSE { width - 1 - i } else { i };
        for r in 0..D {
            let slot = self.slot(r + 1);
            for (k, pending) in window.below[r].iter().enumerate().take(reach) {
                if let Some(i) = (width + k).checked_sub(reach).filter(|&i| i < width) {
                    pending.add_to(ring, slot + column(i));
                }
            }
        }
    }

    /// Zeroes this row's slot for the row that will use it next.
    pub fn clear<S: Sample, R: Ring + ?Sized>(&self, ring: &mut R) {
        let current = self.slot(0);
        ring.clear(current * S::LANES, (current + self.width) * S::LANES);
    }
}

/// Builds the pixels for `d` and runs `then` with them.
pub(crate) fn tone_pixels<T>(input: &Plane<f32>, ramp: &ToneRamp, d: &Diffusion, then: impl PixelsFn<T>) -> T {
    match &d.modulation {
        Modulation::None if ramp.len() == 2 => then.call(&Plain(Tones2::new(input, ramp))),
        Modulation::None => then.call(&Plain(Tones { input, ramp })),
        Modulation::Map { map, amount } => {
            then.call(&Shifted(Tones { input, ramp }, MapShift { map, amount: *amount }))
        }
        Modulation::EdgeEnhance { amount } => then.call(&Shifted(Tones { input, ramp }, EdgeShift { amount: *amount })),
    }
}

pub(crate) fn color_pixels<T>(input: [&Plane<f32>; 3], nearest: &Nearest, d: &Diffusion, then: impl PixelsFn<T>) -> T {
    let colors = Colors::new(input, nearest);
    match &d.modulation {
        Modulation::None => then.call(&Plain(colors)),
        Modulation::Map { map, amount } => then.call(&Shifted(colors, MapShift { map, amount: *amount })),
        Modulation::EdgeEnhance { amount } => then.call(&Shifted(colors, EdgeShift { amount: *amount })),
    }
}

/// Work generic over the pixels of a scan.
pub(crate) trait PixelsFn<T> {
    fn call<P: Pixels + Sync>(self, pixels: &P) -> T;
}

struct Scan<'a> {
    width: u32,
    height: u32,
    d: &'a Diffusion,
    schedule: Schedule,
    cancel: &'a CancelToken,
}

impl PixelsFn<Result<Plane<u8>, Cancelled>> for Scan<'_> {
    fn call<P: Pixels + Sync>(self, pixels: &P) -> Result<Plane<u8>, Cancelled> {
        scan(pixels, self.width, self.height, self.d, self.schedule, self.cancel)
    }
}

pub(crate) fn tone(
    input: &Plane<f32>,
    ramp: &ToneRamp,
    d: &Diffusion,
    schedule: Schedule,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let run = Scan {
        width: input.width(),
        height: input.height(),
        d,
        schedule,
        cancel,
    };
    tone_pixels(input, ramp, d, run)
}

pub(crate) fn color(
    input: [&Plane<f32>; 3],
    nearest: &Nearest,
    d: &Diffusion,
    schedule: Schedule,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let run = Scan {
        width: input[0].width(),
        height: input[0].height(),
        d,
        schedule,
        cancel,
    };
    color_pixels(input, nearest, d, run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KERNELS;
    use dither_color::{Palette, Space};

    /// Runs `d` in the largest shape, whatever the kernel's size.
    fn widest(input: &Plane<f32>, ramp: &ToneRamp, d: &Diffusion) -> Plane<u8> {
        let tones = Plain(Tones { input, ramp });
        scan_in::<_, 17, 8>(&tones, input.width(), input.height(), d, &CancelToken::never()).unwrap()
    }

    fn serial(input: &Plane<f32>, ramp: &ToneRamp, d: &Diffusion) -> Plane<u8> {
        tone(input, ramp, d, Schedule::Serial, &CancelToken::never()).unwrap()
    }

    #[test]
    fn the_shape_never_shows() {
        let input = Plane::from_fn(37, 23, |x, y| ((x * 7 + y * 13) % 29) as f32 / 28.0);
        let ramp = ToneRamp::new(&Palette::gray(3), Space::Srgb);
        for kernel in KERNELS {
            for serpentine in [false, true] {
                let d = Diffusion {
                    serpentine,
                    strength: 0.9,
                    ..Diffusion::new(kernel)
                };
                assert_eq!(
                    serial(&input, &ramp, &d),
                    widest(&input, &ramp, &d),
                    "{}",
                    kernel.name()
                );
            }
        }
    }

    #[test]
    fn two_levels_take_the_fast_path_to_the_same_result() {
        let input = Plane::from_fn(41, 19, |x, y| ((x * 5 + y * 11) % 31) as f32 / 30.0);
        let ramp = ToneRamp::new(&Palette::named("#1a1c2c,#f4f4f4").unwrap(), Space::Srgb);
        for kernel in KERNELS {
            let d = Diffusion {
                clamp: Some(0.3),
                ..Diffusion::new(kernel)
            };
            let general = scan_serial(
                &Plain(Tones {
                    input: &input,
                    ramp: &ramp,
                }),
                41,
                19,
                &d,
                &CancelToken::never(),
            )
            .unwrap();
            assert_eq!(serial(&input, &ramp, &d), general, "{}", kernel.name());
        }
    }

    #[test]
    fn narrow_images_keep_errors_in_bounds() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Srgb);
        for kernel in KERNELS {
            for width in 1..5 {
                let input = Plane::new(width, 6, 0.37f32);
                let d = Diffusion::new(kernel);
                assert_eq!(serial(&input, &ramp, &d), widest(&input, &ramp, &d));
            }
        }
    }
}
