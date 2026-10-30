use std::borrow::Cow;

use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::Nearest;

use crate::map::Thresholds;
use crate::quant::{Colors, Quantizer, Tones, Tones2};
use crate::{
    Adaptive, Dbs, Diffusion, DotDiffusion, Map, Mask, Mix, Riemersma, Schedule, ToneRamp, Variable, diffusion,
    dot_diffusion, mixing, ordered, otsu, riemersma, threshold, variable,
};

/// How to dither.
#[derive(Debug, Clone, PartialEq)]
pub enum Method {
    /// Compare each pixel with a threshold map. [`Map::Constant`] with 32768 takes the nearest color.
    Ordered {
        map: Map,
        /// Color input only: how far thresholds move a color. `None` uses the mean spacing of the
        /// palette's colors.
        spread: Option<f32>,
    },
    /// Ordered dithering by any [`Mask`]: as [`Method::Ordered`] for a [`Mask::Map`], and the
    /// fields with no tile (R2, TPDF noise, line screens, spatiotemporal blue noise).
    Mask {
        mask: Mask,
        /// As for [`Method::Ordered`].
        spread: Option<f32>,
    },
    Diffusion(Diffusion),
    /// Error diffusion with weights chosen by tone: Ostromoukhov or Zhou & Fang.
    Variable(Variable),
    /// Error diffusion along a Hilbert curve.
    Riemersma(Riemersma),
    /// Knuth's dot diffusion, which runs in parallel by class.
    DotDiffusion(DotDiffusion),
    /// A threshold from each pixel's neighbourhood, between the darkest and lightest colors.
    Adaptive(Adaptive),
    /// Otsu's thresholds from the image's histogram: one class per level, so it posterizes into
    /// the levels that best separate the image's tones.
    Otsu,
    /// Ordered dithering that mixes arbitrary palettes: Yliluoma's algorithms and Knoll's.
    Mix(Mix),
    /// Direct binary search: slow, and the closest to the input as the eye sees it.
    ///
    /// [`Method::Adaptive`], [`Method::Otsu`] and this one work on tones: color input is matched
    /// by tone against the palette ordered by tone, as a ramp.
    Dbs(Dbs),
}

/// What to quantize, and against what.
#[derive(Debug, Clone, Copy)]
pub enum Quantize<'a> {
    /// One plane of tones, against the palette ordered by tone.
    Tone { input: &'a Plane<f32>, ramp: &'a ToneRamp },
    /// Three planes of coordinates in the space of `nearest`.
    Color {
        input: [&'a Plane<f32>; 3],
        nearest: &'a Nearest,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("color planes of different sizes")]
    Mismatch,
    /// Settings a method cannot run with.
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
}

/// Dithers to palette indices. `origin` is where the input sits in the whole image: threshold maps
/// use absolute coordinates, so a tile at its origin matches the same region of the whole. Error
/// diffusion depends on everything before it and ignores `origin`.
///
/// Inputs must be finite.
pub fn dither(
    quantize: Quantize<'_>,
    method: &Method,
    origin: [u32; 2],
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    if let Quantize::Color { input, .. } = quantize {
        check_sizes(input)?;
    }
    let out = match (quantize, method) {
        (_, Method::Ordered { map, spread }) => ordered(quantize, map, false, *spread, origin, cancel)?,
        (_, Method::Mask { mask, spread }) => ordered(quantize, mask, mask.is_tpdf(), *spread, origin, cancel)?,
        (_, Method::Diffusion(d)) => return diffuse(quantize, d, Schedule::Auto, cancel),
        (_, Method::Variable(v)) => with_quantizer(quantize, VariableScan(v, cancel))?,
        (_, Method::Riemersma(r)) => with_quantizer(quantize, RiemersmaScan(r, cancel))?,
        (_, Method::DotDiffusion(d)) => with_quantizer(quantize, DotScan(d, cancel))?,
        (_, Method::Adaptive(a)) => {
            let (tones, ramp) = by_tone(quantize);
            threshold::adaptive_threshold(&tones, &ramp, a, tones.rect(), cancel)?
        }
        (_, Method::Otsu) => {
            let (tones, ramp) = by_tone(quantize);
            let thresholds = otsu(&tones, ramp.len());
            threshold::classify(&tones, &thresholds, &ramp, cancel)?
        }
        (_, Method::Dbs(d)) => {
            let (tones, ramp) = by_tone(quantize);
            crate::dbs(&tones, &ramp, d, |_, _| true, cancel)?
        }
        (_, Method::Mix(m)) => return mixing::mix(quantize, m, origin, cancel),
    };
    Ok(out)
}

/// Ordered dithering by `thresholds`. `wide` reads them as TPDF noise added before rounding.
fn ordered<T: Thresholds>(
    quantize: Quantize<'_>,
    thresholds: &T,
    wide: bool,
    spread: Option<f32>,
    origin: [u32; 2],
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    match quantize {
        Quantize::Tone { input, ramp } => thresholds.with(ordered::Tone {
            input,
            ramp,
            origin,
            cancel,
            wide,
        }),
        Quantize::Color { input, nearest } => {
            // TPDF noise reaches a whole spacing either way.
            let spread = spread.unwrap_or_else(|| nearest.mean_spacing()) * if wide { 2.0 } else { 1.0 };
            thresholds.with(ordered::Color {
                input,
                nearest,
                spread,
                origin,
                cancel,
            })
        }
    }
}

/// Work generic over how pixels are quantized: a scan for any [`Quantizer`].
pub(crate) trait QuantizerFn<T> {
    fn call<Q: Quantizer>(self, q: &Q, width: u32, height: u32) -> T;
}

/// Builds the quantizer for `quantize` and runs `f` with it. Two-level ramps get the faster
/// quantizer, which gives the same results.
pub(crate) fn with_quantizer<T>(quantize: Quantize<'_>, f: impl QuantizerFn<T>) -> T {
    match quantize {
        Quantize::Tone { input, ramp } if ramp.len() == 2 => {
            f.call(&Tones2::new(input, ramp), input.width(), input.height())
        }
        Quantize::Tone { input, ramp } => f.call(&Tones { input, ramp }, input.width(), input.height()),
        Quantize::Color { input, nearest } => f.call(&Colors::new(input, nearest), input[0].width(), input[0].height()),
    }
}

struct VariableScan<'a>(&'a Variable, &'a CancelToken);

impl QuantizerFn<Result<Plane<u8>, Cancelled>> for VariableScan<'_> {
    fn call<Q: Quantizer>(self, q: &Q, w: u32, h: u32) -> Result<Plane<u8>, Cancelled> {
        variable::scan(q, w, h, self.0, self.1)
    }
}

struct RiemersmaScan<'a>(&'a Riemersma, &'a CancelToken);

impl QuantizerFn<Result<Plane<u8>, Cancelled>> for RiemersmaScan<'_> {
    fn call<Q: Quantizer>(self, q: &Q, w: u32, h: u32) -> Result<Plane<u8>, Cancelled> {
        riemersma::scan(q, w, h, self.0, self.1)
    }
}

struct DotScan<'a>(&'a DotDiffusion, &'a CancelToken);

impl QuantizerFn<Result<Plane<u8>, Cancelled>> for DotScan<'_> {
    fn call<Q: Quantizer>(self, q: &Q, w: u32, h: u32) -> Result<Plane<u8>, Cancelled> {
        dot_diffusion::scan(q, w, h, self.0, self.1)
    }
}

/// Error diffusion with a choice of [`Schedule`]. Every schedule gives the same result bit for
/// bit; [`dither`] uses [`Schedule::Auto`].
pub fn diffuse(
    quantize: Quantize<'_>,
    d: &Diffusion,
    schedule: Schedule,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Error> {
    let out = match quantize {
        Quantize::Tone { input, ramp } => diffusion::tone(input, ramp, d, schedule, cancel)?,
        Quantize::Color { input, nearest } => {
            check_sizes(input)?;
            diffusion::color(input, nearest, d, schedule, cancel)?
        }
    };
    Ok(out)
}

/// The tones of the input and the palette as a ramp. Colors take the tone of their luminance in
/// their space, as gray ramps do.
fn by_tone<'a>(quantize: Quantize<'a>) -> (Cow<'a, Plane<f32>>, Cow<'a, ToneRamp>) {
    match quantize {
        Quantize::Tone { input, ramp } => (Cow::Borrowed(input), Cow::Borrowed(ramp)),
        Quantize::Color {
            input: [a, b, c],
            nearest,
        } => {
            let space = nearest.space();
            let tone = |v: [f32; 3]| space.tone(space.linear(v)).clamp(0.0, 1.0);
            let tones = Plane::from_fn(a.width(), a.height(), |x, y| {
                tone([a.get(x, y), b.get(x, y), c.get(x, y)])
            });
            let levels: Vec<f32> = nearest.coords().iter().map(|&c| tone(c)).collect();
            (Cow::Owned(tones), Cow::Owned(ToneRamp::from_tones(&levels)))
        }
    }
}

fn check_sizes([a, b, c]: [&Plane<f32>; 3]) -> Result<(), Error> {
    let size = (a.width(), a.height());
    if (b.width(), b.height()) != size || (c.width(), c.height()) != size {
        return Err(Error::Mismatch);
    }
    Ok(())
}
