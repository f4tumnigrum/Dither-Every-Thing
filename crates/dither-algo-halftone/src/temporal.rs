//! Dithering video: fewer pixels flipping between frames where the picture holds still.
//!
//! - **Hysteresis**: a pixel keeps last frame's color unless its value moves past the threshold
//!   by more than `δ` palette steps, so noise in the source no longer flips it back and forth.
//! - **Stable diffusion** (a heuristic): where the input has not changed since the last frame, a
//!   pixel keeps its color and passes on the error it passed on then; only pixels whose input
//!   changed are diffused again, starting from the error the still pixels left.
//! - **Flicker**: the fraction of pixels that flip although their input held still, for tests and
//!   for the UI to warn about.

use std::sync::atomic::{AtomicU32, Ordering};

use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::Nearest;

use crate::diffusion::{self, Pixels, PixelsFn};
use crate::map::{MapRun, Thresholds};
use crate::quant::{Sample, atomics, ramp_step};
use crate::tone::code;
use crate::{Diffusion, Error, Method, Quantize, Schedule, ToneRamp, dither};

/// Palette values by index, for the indices a quantizer can give.
fn values(quantize: Quantize<'_>) -> Vec<Option<[f32; 3]>> {
    let mut out = vec![None; 256];
    match quantize {
        Quantize::Tone { ramp, .. } => {
            for level in 0..ramp.len() {
                out[usize::from(ramp.palette_index(level))] = Some([ramp.tone(level), 0.0, 0.0]);
            }
        }
        Quantize::Color { nearest, .. } => {
            for (i, &c) in nearest.coords().iter().enumerate() {
                out[i] = Some(c);
            }
        }
    }
    out
}

fn size(quantize: Quantize<'_>) -> (u32, u32) {
    match quantize {
        Quantize::Tone { input, .. } => (input.width(), input.height()),
        Quantize::Color { input, .. } => (input[0].width(), input[0].height()),
    }
}

fn planes(quantize: Quantize<'_>) -> Vec<&Plane<f32>> {
    match quantize {
        Quantize::Tone { input, .. } => vec![input],
        Quantize::Color { input, .. } => input.to_vec(),
    }
}

/// Keeps the previous frame's color when it is within `margin` of the best one.
struct Sticky<'a, P> {
    inner: &'a P,
    previous: &'a Plane<u8>,
    values: Vec<Option<[f32; 3]>>,
    margin: f32,
}

impl<P: Pixels + Sync> Pixels for Sticky<'_, P> {
    type S = P::S;
    #[inline]
    fn input(&self, x: usize, y: u32) -> P::S {
        self.inner.input(x, y)
    }
    #[inline]
    fn quantize(&self, value: P::S, x: usize, y: u32) -> (u8, P::S) {
        let (index, error) = self.inner.quantize(value, x, y);
        let before = self.previous.row(y)[x];
        if before != index
            && let Some(v) = self.values[usize::from(before)]
        {
            let kept = value.sub(P::S::from_lanes(v));
            if kept.length() <= error.length() + self.margin {
                return (before, kept);
            }
        }
        (index, error)
    }
}

struct StickyScan<'a> {
    width: u32,
    height: u32,
    d: &'a Diffusion,
    previous: &'a Plane<u8>,
    values: Vec<Option<[f32; 3]>>,
    margin: f32,
    cancel: &'a CancelToken,
}

impl PixelsFn<Result<Plane<u8>, Cancelled>> for StickyScan<'_> {
    fn call<P: Pixels + Sync>(self, pixels: &P) -> Result<Plane<u8>, Cancelled> {
        let sticky = Sticky {
            inner: pixels,
            previous: self.previous,
            values: self.values,
            margin: self.margin,
        };
        diffusion::scan(&sticky, self.width, self.height, self.d, Schedule::Auto, self.cancel)
    }
}

/// Ordered dithering of tones with hysteresis, in 16-bit codes like the plain method.
struct StickyTone<'a> {
    input: &'a Plane<f32>,
    ramp: &'a ToneRamp,
    previous: &'a Plane<u8>,
    /// The level of each palette index, or `u16::MAX`.
    level_of: [u16; 256],
    delta: i32,
    origin: [u32; 2],
    cancel: &'a CancelToken,
}

impl MapRun<Result<Plane<u8>, Cancelled>> for StickyTone<'_> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> Result<Plane<u8>, Cancelled> {
        let [ox, oy] = self.origin;
        let mut out = Plane::new(self.input.width(), self.input.height(), 0u8);
        for y in 0..self.input.height() {
            if y % 16 == 0 {
                self.cancel.check()?;
            }
            let (source, before, row) = (self.input.row(y), self.previous.row(y), out.row_mut(y));
            for (x, o) in row.iter_mut().enumerate() {
                let c = code(source[x]);
                let (level, fraction) = self.ramp.locate(c);
                let t = i32::from(threshold((x as u32).wrapping_add(ox), y.wrapping_add(oy)));
                let f = i32::from(fraction);
                let was = usize::from(self.level_of[usize::from(before[x])]);
                // The ends of the ramp stay exact, as in the plain method.
                let up = if self.ramp.at_end(c) {
                    false
                } else if was == level + 1 {
                    f + self.delta > t
                } else if was == level {
                    f > t + self.delta
                } else {
                    f > t
                };
                *o = self.ramp.palette_index(level + usize::from(up));
            }
        }
        Ok(out)
    }
}

/// Ordered dithering of colors with hysteresis.
struct StickyColor<'a> {
    input: [&'a Plane<f32>; 3],
    nearest: &'a Nearest,
    spread: f32,
    previous: &'a Plane<u8>,
    margin: f32,
    origin: [u32; 2],
    cancel: &'a CancelToken,
}

impl MapRun<Result<Plane<u8>, Cancelled>> for StickyColor<'_> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> Result<Plane<u8>, Cancelled> {
        let [a, b, c] = self.input;
        let chroma = if self.nearest.space() == dither_color::Space::Oklab {
            0.0
        } else {
            1.0
        };
        let coords = self.nearest.coords();
        let distance = |p: [f32; 3], q: [f32; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]].length();
        let [ox, oy] = self.origin;
        let mut out = Plane::new(a.width(), a.height(), 0u8);
        for y in 0..a.height() {
            if y % 16 == 0 {
                self.cancel.check()?;
            }
            let (ra, rb, rc, before) = (a.row(y), b.row(y), c.row(y), self.previous.row(y));
            for (x, o) in out.row_mut(y).iter_mut().enumerate() {
                let t = f32::from(threshold((x as u32).wrapping_add(ox), y.wrapping_add(oy)));
                let offset = (t / 65536.0 - 0.5) * self.spread;
                let color = [ra[x] + offset, rb[x] + offset * chroma, rc[x] + offset * chroma];
                let index = self.nearest.find(color);
                let was = usize::from(before[x]);
                *o = if was != index
                    && was < coords.len()
                    && distance(color, coords[was]) <= distance(color, coords[index]) + self.margin
                {
                    was as u8
                } else {
                    index as u8
                };
            }
        }
        Ok(out)
    }
}

/// Dithers with hysteresis against `previous`, last frame's result with the same palette: a
/// pixel keeps last frame's color unless the plain method's choice beats it by more than
/// `amount` palette steps. With no previous frame, or one of another size, this is the plain
/// method. Ordered methods (except TPDF noise) and error diffusion support it.
pub fn hysteresis(
    quantize: Quantize<'_>,
    method: &Method,
    previous: Option<&Plane<u8>>,
    amount: f32,
    origin: [u32; 2],
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    let (width, height) = size(quantize);
    let Some(previous) = previous.filter(|p| (p.width(), p.height()) == (width, height)) else {
        return dither(quantize, method, origin, cancel);
    };
    let amount = amount.max(0.0);
    let ordered = |thresholds: &dyn ThresholdsRun, spread: Option<f32>| -> Result<Plane<u8>, Error> {
        Ok(match quantize {
            Quantize::Tone { input, ramp } => {
                let mut level_of = [u16::MAX; 256];
                for level in 0..ramp.len() {
                    level_of[usize::from(ramp.palette_index(level))] = level as u16;
                }
                thresholds.tone(StickyTone {
                    input,
                    ramp,
                    previous,
                    level_of,
                    delta: (amount * 65536.0).min(65536.0) as i32,
                    origin,
                    cancel,
                })?
            }
            Quantize::Color { input, nearest } => {
                let spacing = nearest.mean_spacing();
                thresholds.color(StickyColor {
                    input,
                    nearest,
                    spread: spread.unwrap_or(spacing),
                    previous,
                    margin: amount * spacing,
                    origin,
                    cancel,
                })?
            }
        })
    };
    match method {
        Method::Ordered { map, spread } => ordered(map, *spread),
        Method::Mask { mask, spread } if !mask.is_tpdf() => ordered(mask, *spread),
        Method::Diffusion(d) => {
            let (step, values) = match quantize {
                Quantize::Tone { ramp, .. } => (ramp_step(ramp), values(quantize)),
                Quantize::Color { nearest, .. } => (nearest.mean_spacing(), values(quantize)),
            };
            let scan = StickyScan {
                width,
                height,
                d,
                previous,
                values,
                margin: amount * step,
                cancel,
            };
            Ok(match quantize {
                Quantize::Tone { input, ramp } => diffusion::tone_pixels(input, ramp, d, scan)?,
                Quantize::Color { input, nearest } => {
                    if planes(quantize)
                        .iter()
                        .any(|p| (p.width(), p.height()) != (width, height))
                    {
                        return Err(Error::Mismatch);
                    }
                    diffusion::color_pixels(input, nearest, d, scan)?
                }
            })
        }
        _ => Err(Error::Invalid(
            "hysteresis works with ordered methods and error diffusion".into(),
        )),
    }
}

/// A [`Map`](crate::Map) or [`Mask`](crate::Mask) run with either sticky loop; object-safe, unlike
/// [`Thresholds`].
trait ThresholdsRun {
    fn tone(&self, run: StickyTone<'_>) -> Result<Plane<u8>, Cancelled>;
    fn color(&self, run: StickyColor<'_>) -> Result<Plane<u8>, Cancelled>;
}

impl<T: Thresholds> ThresholdsRun for T {
    fn tone(&self, run: StickyTone<'_>) -> Result<Plane<u8>, Cancelled> {
        self.with(run)
    }
    fn color(&self, run: StickyColor<'_>) -> Result<Plane<u8>, Cancelled> {
        self.with(run)
    }
}

/// What stable diffusion keeps between frames.
#[derive(Debug, Default)]
pub struct Stability {
    last: Option<Frame>,
}

#[derive(Debug)]
struct Frame {
    inputs: Vec<Plane<f32>>,
    output: Plane<u8>,
    /// The error each pixel passed on, `LANES` per pixel.
    errors: Vec<f32>,
}

impl Stability {
    /// Forgets the last frame, as after a cut or a change of palette.
    pub fn clear(&mut self) {
        self.last = None;
    }

    /// Last frame's result, if any.
    pub fn output(&self) -> Option<&Plane<u8>> {
        self.last.as_ref().map(|f| &f.output)
    }
}

/// Keeps still pixels as they were and records the error of every pixel.
struct Frozen<'a, P> {
    inner: &'a P,
    width: usize,
    inputs: Vec<&'a Plane<f32>>,
    last: Option<&'a Frame>,
    tolerance: f32,
    errors: &'a [AtomicU32],
}

impl<P: Pixels> Frozen<'_, P> {
    #[inline]
    fn still(&self, last: &Frame, x: usize, y: u32) -> bool {
        self.inputs
            .iter()
            .zip(&last.inputs)
            .all(|(now, then)| (now.row(y)[x] - then.row(y)[x]).abs() <= self.tolerance)
    }
}

impl<P: Pixels + Sync> Pixels for Frozen<'_, P> {
    type S = P::S;
    #[inline]
    fn input(&self, x: usize, y: u32) -> P::S {
        self.inner.input(x, y)
    }
    #[inline]
    fn quantize(&self, value: P::S, x: usize, y: u32) -> (u8, P::S) {
        let at = y as usize * self.width + x;
        let lanes = P::S::LANES;
        let (index, error) = match self.last {
            Some(last) if self.still(last, x, y) => {
                let mut e = [0f32; 3];
                e[..lanes].copy_from_slice(&last.errors[at * lanes..at * lanes + lanes]);
                (last.output.as_slice()[at], P::S::from_lanes(e))
            }
            _ => self.inner.quantize(value, x, y),
        };
        // Each pixel is quantized once, by one thread.
        for (k, &v) in error.lanes()[..lanes].iter().enumerate() {
            self.errors[at * lanes + k].store(v.to_bits(), Ordering::Relaxed);
        }
        (index, error)
    }
}

struct FrozenScan<'a> {
    width: u32,
    height: u32,
    d: &'a Diffusion,
    inputs: Vec<&'a Plane<f32>>,
    last: Option<&'a Frame>,
    tolerance: f32,
    errors: &'a [AtomicU32],
    cancel: &'a CancelToken,
}

impl PixelsFn<Result<Plane<u8>, Cancelled>> for FrozenScan<'_> {
    fn call<P: Pixels + Sync>(self, pixels: &P) -> Result<Plane<u8>, Cancelled> {
        let frozen = Frozen {
            inner: pixels,
            width: self.width as usize,
            inputs: self.inputs,
            last: self.last,
            tolerance: self.tolerance,
            errors: self.errors,
        };
        diffusion::scan(&frozen, self.width, self.height, self.d, Schedule::Auto, self.cancel)
    }
}

/// Error diffusion that holds still where the input does: pixels whose input moved by at most
/// `tolerance` (in every channel) since the frame in `state` keep their color and pass on the error
/// they passed on then; the rest diffuse as usual. `state` then holds this frame. The palette must
/// stay the same between frames; [`Stability::clear`] after changing it.
pub fn stable_diffusion(
    quantize: Quantize<'_>,
    d: &Diffusion,
    tolerance: f32,
    state: &mut Stability,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    let (width, height) = size(quantize);
    let inputs = planes(quantize);
    if inputs.iter().any(|p| (p.width(), p.height()) != (width, height)) {
        return Err(Error::Mismatch);
    }
    let lanes = inputs.len();
    let last = state
        .last
        .as_ref()
        .filter(|f| f.inputs.len() == lanes && (f.output.width(), f.output.height()) == (width, height));
    let errors = atomics(width as usize * height as usize * lanes);
    let scan = FrozenScan {
        width,
        height,
        d,
        inputs: inputs.clone(),
        last,
        tolerance: tolerance.max(0.0),
        errors: &errors,
        cancel,
    };
    let output = match quantize {
        Quantize::Tone { input, ramp } => diffusion::tone_pixels(input, ramp, d, scan)?,
        Quantize::Color { input, nearest } => diffusion::color_pixels(input, nearest, d, scan)?,
    };
    state.last = Some(Frame {
        inputs: inputs.into_iter().cloned().collect(),
        output: output.clone(),
        errors: errors
            .iter()
            .map(|e| f32::from_bits(e.load(Ordering::Relaxed)))
            .collect(),
    });
    Ok(output)
}

/// The fraction of pixels whose result changed between two frames although their input held still
/// (moved by at most `tolerance` in every plane): 0 when nothing still flips, or when nothing held
/// still.
///
/// # Panics
/// If the planes and results differ in size or the inputs in count.
pub fn flicker(
    before: &[&Plane<f32>],
    after: &[&Plane<f32>],
    before_out: &Plane<u8>,
    after_out: &Plane<u8>,
    tolerance: f32,
) -> f32 {
    assert_eq!(before.len(), after.len(), "input planes");
    let size = (before_out.width(), before_out.height());
    assert_eq!(
        size,
        (after_out.width(), after_out.height()),
        "results of different sizes"
    );
    assert!(
        before.iter().chain(after).all(|p| (p.width(), p.height()) == size),
        "inputs of another size"
    );
    let (mut still, mut flips) = (0u64, 0u64);
    for i in 0..before_out.len() {
        if before
            .iter()
            .zip(after)
            .all(|(b, a)| (b.as_slice()[i] - a.as_slice()[i]).abs() <= tolerance)
        {
            still += 1;
            flips += u64::from(before_out.as_slice()[i] != after_out.as_slice()[i]);
        }
    }
    if still == 0 {
        0.0
    } else {
        (flips as f64 / still as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KERNELS, Map, Matrix};
    use dither_base::hash;
    use dither_color::{Palette, Space};
    use std::sync::Arc;

    /// A gradient with a little noise that changes every frame, as a camera gives.
    fn noisy(frame: u32) -> Plane<f32> {
        Plane::from_fn(64, 48, |x, y| {
            let n = hash::to_unit(hash::coord(9, x, y, frame)) - 0.5;
            (x as f32 / 63.0 + n * 0.02).clamp(0.0, 1.0)
        })
    }

    fn run_frames(mut step: impl FnMut(&Plane<f32>, Option<&Plane<u8>>) -> Plane<u8>) -> f32 {
        let mut previous: Option<(Plane<f32>, Plane<u8>)> = None;
        let mut total = 0.0;
        for frame in 0..6 {
            let input = noisy(frame);
            let out = step(&input, previous.as_ref().map(|p| &p.1));
            if let Some((before, before_out)) = &previous {
                total += flicker(&[before], &[&input], before_out, &out, 0.05);
            }
            previous = Some((input, out));
        }
        total / 5.0
    }

    #[test]
    fn hysteresis_cuts_flicker() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let never = CancelToken::never();
        for method in [
            Method::Ordered {
                map: Map::Matrix(Arc::new(Matrix::bayer(3))),
                spread: None,
            },
            Method::Diffusion(Diffusion::new(&KERNELS[0])),
        ] {
            let plain =
                run_frames(|input, _| dither(Quantize::Tone { input, ramp: &ramp }, &method, [0, 0], &never).unwrap());
            let sticky = run_frames(|input, previous| {
                hysteresis(
                    Quantize::Tone { input, ramp: &ramp },
                    &method,
                    previous,
                    0.3,
                    [0, 0],
                    &never,
                )
                .unwrap()
            });
            assert!(sticky < plain * 0.5, "{method:?}: {sticky} vs {plain}");
        }
    }

    #[test]
    fn hysteresis_of_nothing_is_the_plain_method() {
        let ramp = ToneRamp::new(&Palette::gray(3), Space::Srgb);
        let input = noisy(0);
        let method = Method::Diffusion(Diffusion::new(&KERNELS[2]));
        let q = Quantize::Tone {
            input: &input,
            ramp: &ramp,
        };
        let never = CancelToken::never();
        let plain = dither(q, &method, [0, 0], &never).unwrap();
        assert_eq!(hysteresis(q, &method, None, 0.5, [0, 0], &never).unwrap(), plain);
        // A zero margin keeps the previous color only on exact ties.
        let other = dither(
            q,
            &Method::Ordered {
                map: Map::Constant(32768),
                spread: None,
            },
            [0, 0],
            &never,
        )
        .unwrap();
        let ordered = Method::Ordered {
            map: Map::Matrix(Arc::new(Matrix::bayer(2))),
            spread: None,
        };
        assert_eq!(
            hysteresis(q, &ordered, Some(&other), 0.0, [0, 0], &never).unwrap(),
            dither(q, &ordered, [0, 0], &never).unwrap()
        );
    }

    #[test]
    fn hysteresis_on_colors() {
        let palette = Palette::named("pico-8").unwrap();
        let nearest = Nearest::new(&palette, Space::Oklab);
        let never = CancelToken::never();
        let method = Method::Ordered {
            map: Map::Matrix(Arc::new(Matrix::bayer(3))),
            spread: None,
        };
        let frame = |f: u32| {
            let p = noisy(f);
            [p.clone(), p.map(|v| v * 0.1), p.map(|v| -v * 0.1)]
        };
        let (a, b) = (frame(0), frame(1));
        let qa = Quantize::Color {
            input: [&a[0], &a[1], &a[2]],
            nearest: &nearest,
        };
        let qb = Quantize::Color {
            input: [&b[0], &b[1], &b[2]],
            nearest: &nearest,
        };
        let first = dither(qa, &method, [0, 0], &never).unwrap();
        let plain = dither(qb, &method, [0, 0], &never).unwrap();
        let sticky = hysteresis(qb, &method, Some(&first), 0.3, [0, 0], &never).unwrap();
        fn ins(f: &[Plane<f32>; 3]) -> [&Plane<f32>; 3] {
            [&f[0], &f[1], &f[2]]
        }
        let flicker_plain = flicker(&ins(&a), &ins(&b), &first, &plain, 0.05);
        let flicker_sticky = flicker(&ins(&a), &ins(&b), &first, &sticky, 0.05);
        assert!(flicker_sticky < flicker_plain, "{flicker_sticky} vs {flicker_plain}");
    }

    #[test]
    fn stable_diffusion_holds_still_regions() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        let d = Diffusion::new(&KERNELS[0]);
        let never = CancelToken::never();
        let mut state = Stability::default();
        // A still gradient with a moving square in the left half.
        let frame = |f: u32| {
            Plane::from_fn(80, 40, |x, y| {
                let left = 4 + f * 3;
                if (left..left + 8).contains(&x) && (10..18).contains(&y) {
                    0.9
                } else {
                    x as f32 / 79.0
                }
            })
        };
        let first_in = frame(0);
        let first = stable_diffusion(
            Quantize::Tone {
                input: &first_in,
                ramp: &ramp,
            },
            &d,
            0.0,
            &mut state,
            &never,
        )
        .unwrap();
        // The first frame is plain error diffusion.
        assert_eq!(
            first,
            dither(
                Quantize::Tone {
                    input: &first_in,
                    ramp: &ramp
                },
                &Method::Diffusion(d.clone()),
                [0, 0],
                &never
            )
            .unwrap()
        );
        let second_in = frame(1);
        let second = stable_diffusion(
            Quantize::Tone {
                input: &second_in,
                ramp: &ramp,
            },
            &d,
            0.0,
            &mut state,
            &never,
        )
        .unwrap();
        assert_eq!(flicker(&[&first_in], &[&second_in], &first, &second, 0.0), 0.0);
        let plain = dither(
            Quantize::Tone {
                input: &second_in,
                ramp: &ramp,
            },
            &Method::Diffusion(d.clone()),
            [0, 0],
            &never,
        )
        .unwrap();
        assert!(flicker(&[&first_in], &[&second_in], &first, &plain, 0.0) > 0.0);
        // The moved square is diffused again.
        assert_ne!(
            second.crop(dither_base::Rect::new(4, 10, 14, 8)),
            first.crop(dither_base::Rect::new(4, 10, 14, 8))
        );
        // The tone holds on average.
        let mean = |p: &Plane<u8>| p.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / p.len() as f32;
        let want = second_in.as_slice().iter().sum::<f32>() / second_in.len() as f32;
        assert!((mean(&second) - want).abs() < 0.02);
    }

    #[test]
    fn flicker_counts_only_still_pixels() {
        let a = Plane::from_fn(4, 1, |x, _| x as f32);
        let b = Plane::from_fn(4, 1, |x, _| if x == 0 { 9.0 } else { x as f32 });
        let out_a = Plane::from_vec(4, 1, vec![0, 0, 1, 1]).unwrap();
        let out_b = Plane::from_vec(4, 1, vec![1, 1, 1, 1]).unwrap();
        // Pixel 0 moved; of the other three, pixel 1 flipped.
        assert!((flicker(&[&a], &[&b], &out_a, &out_b, 0.0) - 1.0 / 3.0).abs() < 1e-6);
    }
}
