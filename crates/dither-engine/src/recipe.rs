use std::borrow::Cow;

use dither_algo_filter::{resize, unsharp};
use dither_algo_halftone::{Options, Quantize, ToneRamp, dither, method};
use dither_algo_tone::{Adjust, apply, levels};
use dither_base::par::{BAND_ROWS, for_each_band_zip, try_for_each_band};
use dither_base::{CancelToken, Image, Plane};
use dither_color::{Indexed, Nearest, Palette, Rgb8, Space};

/// How pixels meet the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// Tone for ramps (grays, duotones, Game Boy greens), color for the rest.
    #[default]
    Auto,
    /// By tone alone, against the palette ordered by tone.
    Tone,
    /// By nearest color.
    Color,
}

impl Mode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tone => "tone",
            Self::Color => "color",
        }
    }
}

/// Everything that decides a render, from a decoded image to palette indices.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub palette: Palette,
    pub mode: Mode,
    pub space: Space,
    /// A name from [`dither_algo_halftone::ALGORITHMS`].
    pub algorithm: String,
    pub options: Options,
    /// Dither at `1 / pixel_size` of the input size; each dithered pixel then stands for this many.
    pub pixel_size: u32,
    /// Exposure in stops, in linear light.
    pub exposure: f32,
    pub adjust: Adjust,
    /// Unsharp-mask amount at a radius of one working pixel.
    pub sharpen: f32,
    /// What transparent pixels show.
    pub matte: Rgb8,
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            palette: Palette::gray(2),
            mode: Mode::Auto,
            space: Space::Srgb,
            algorithm: "floyd-steinberg".into(),
            options: Options::default(),
            pixel_size: 1,
            exposure: 0.0,
            adjust: Adjust::default(),
            sharpen: 0.0,
            matte: Rgb8::WHITE,
        }
    }
}

/// The steps of [`render`], reported as each one starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    Resize,
    Prepare,
    Dither,
}

impl Stage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Resize => "resize",
            Self::Prepare => "prepare",
            Self::Dither => "dither",
        }
    }
}

#[derive(Debug)]
pub struct Rendered {
    pub indexed: Indexed,
    /// The mode `Auto` resolved to.
    pub mode: Mode,
    pub pixel_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("no algorithm named {0:?}")]
    UnknownAlgorithm(String),
    #[error(transparent)]
    Dither(#[from] dither_algo_halftone::Error),
}

/// The working size for an input size and a pixel size: the input divided, rounded, at least 1.
fn work_size(side: u32, pixel_size: u32) -> u32 {
    ((f64::from(side) / f64::from(pixel_size.max(1))).round() as u32).max(1)
}

/// Renders `image` (linear light, any layout) by `recipe`. `stage` hears each step as it starts.
#[expect(
    clippy::float_cmp,
    reason = "exposure is skipped only when it is exactly the identity"
)]
pub fn render(
    image: &Image,
    recipe: &Recipe,
    cancel: &CancelToken,
    stage: &mut dyn FnMut(Stage),
) -> Result<Rendered, Error> {
    let method =
        method(&recipe.algorithm, &recipe.options).ok_or_else(|| Error::UnknownAlgorithm(recipe.algorithm.clone()))?;
    let mode = match recipe.mode {
        Mode::Auto if recipe.palette.is_ramp() => Mode::Tone,
        Mode::Auto => Mode::Color,
        mode => mode,
    };
    let space = recipe.space;

    stage(Stage::Resize);
    let (width, height) = (
        work_size(image.width(), recipe.pixel_size),
        work_size(image.height(), recipe.pixel_size),
    );
    let working = working(image, recipe.matte, width, height);
    cancel.check().map_err(dither_algo_halftone::Error::from)?;

    stage(Stage::Prepare);
    let gain = 2f32.powf(recipe.exposure);
    let gain = if gain == 1.0 { None } else { Some(gain) };
    let indices = match mode {
        Mode::Tone => {
            let mut tone = tones(&working, space, gain);
            unsharp(&mut tone, 1.0, recipe.sharpen);
            adjust(&mut [&mut tone], &recipe.adjust);
            let ramp = ToneRamp::new(&recipe.palette, space);
            stage(Stage::Dither);
            dither(
                Quantize::Tone {
                    input: &tone,
                    ramp: &ramp,
                },
                &method,
                [0, 0],
                cancel,
            )?
        }
        Mode::Color | Mode::Auto => {
            let [mut a, mut b, mut c] = colors(&working, space, gain);
            // Adjust lightness only in OKLab; in RGB spaces adjust all three channels alike.
            if space == Space::Oklab {
                unsharp(&mut a, 1.0, recipe.sharpen);
                adjust(&mut [&mut a], &recipe.adjust);
            } else {
                for plane in [&mut a, &mut b, &mut c] {
                    unsharp(plane, 1.0, recipe.sharpen);
                }
                adjust(&mut [&mut a, &mut b, &mut c], &recipe.adjust);
            }
            let nearest = Nearest::new(&recipe.palette, space);
            stage(Stage::Dither);
            dither(
                Quantize::Color {
                    input: [&a, &b, &c],
                    nearest: &nearest,
                },
                &method,
                [0, 0],
                cancel,
            )?
        }
    };
    Ok(Rendered {
        indexed: Indexed::new(indices, recipe.palette.clone()),
        mode,
        pixel_size: recipe.pixel_size.max(1),
    })
}

/// The color planes at the working size, one (gray) or three (RGB), with transparency composited
/// over `matte` first. Borrows the image's planes when nothing needs to change.
fn working(image: &Image, matte: Rgb8, width: u32, height: u32) -> Cow<'_, [Plane<f32>]> {
    let mut planes = Cow::Borrowed(image.color_planes());
    if let Some(alpha) = image.alpha() {
        planes = Cow::Owned(composite(&planes, alpha, matte));
    }
    if (width, height) == (image.width(), image.height()) {
        return planes;
    }
    Cow::Owned(planes.iter().map(|plane| resize(plane, width, height)).collect())
}

/// Straight color over a matte, at full size so that resizing averages the composited result.
fn composite(planes: &[Plane<f32>], alpha: &Plane<f32>, matte: Rgb8) -> Vec<Plane<f32>> {
    let m = matte.linear();
    let gray = planes.len() == 1 && matte.is_gray();
    let sources: Vec<&Plane<f32>> = if planes.len() == 1 && !gray {
        vec![&planes[0]; 3]
    } else {
        planes.iter().collect()
    };
    sources
        .iter()
        .zip(m)
        .map(|(plane, m)| {
            let data = plane
                .as_slice()
                .iter()
                .zip(alpha.as_slice())
                .map(|(v, a)| v * a + m * (1.0 - a))
                .collect();
            Plane::from_vec(plane.width(), plane.height(), data).expect("same size")
        })
        .collect()
}

fn blank(planes: &[Plane<f32>]) -> Plane<f32> {
    Plane::new(planes[0].width(), planes[0].height(), 0.0)
}

/// One plane of tones in `space`, `0..=1`, from gray or RGB planes in linear light.
fn tones(planes: &[Plane<f32>], space: Space, gain: Option<f32>) -> Plane<f32> {
    let gain = gain.unwrap_or(1.0);
    let mut out = blank(planes);
    let width = out.width() as usize;
    for_each_band_zip([out.as_mut_slice()], width, BAND_ROWS, |first, [band]| {
        for (i, row) in band.chunks_mut(width).enumerate() {
            let y = (first + i) as u32;
            if let [gray] = planes {
                for (out, &v) in row.iter_mut().zip(gray.row(y)) {
                    *out = space.tone_of_luminance(v * gain).clamp(0.0, 1.0);
                }
            } else {
                let (r, g, b) = (planes[0].row(y), planes[1].row(y), planes[2].row(y));
                for (x, out) in row.iter_mut().enumerate() {
                    *out = space.tone([r[x] * gain, g[x] * gain, b[x] * gain]).clamp(0.0, 1.0);
                }
            }
        }
    });
    out
}

/// Three planes of coordinates in `space` from gray or RGB planes in linear light, clamped to sRGB's gamut.
fn colors(planes: &[Plane<f32>], space: Space, gain: Option<f32>) -> [Plane<f32>; 3] {
    let gain = gain.unwrap_or(1.0);
    let mut out = [blank(planes), blank(planes), blank(planes)];
    let width = out[0].width() as usize;
    let [a, b, c] = &mut out;
    for_each_band_zip(
        [a.as_mut_slice(), b.as_mut_slice(), c.as_mut_slice()],
        width,
        BAND_ROWS,
        |first, bands| {
            let [a, b, c] = bands;
            let rows = a.chunks_mut(width).zip(b.chunks_mut(width)).zip(c.chunks_mut(width));
            for (i, ((a, b), c)) in rows.enumerate() {
                let y = (first + i) as u32;
                let source: [&[f32]; 3] = match planes {
                    [gray] => [gray.row(y); 3],
                    _ => [planes[0].row(y), planes[1].row(y), planes[2].row(y)],
                };
                for (x, ((a, b), c)) in a.iter_mut().zip(b).zip(c).enumerate() {
                    let at = |row: &[f32]| (row[x] * gain).clamp(0.0, 1.0);
                    let rgb = [at(source[0]), at(source[1]), at(source[2])];
                    [*a, *b, *c] = space.color(rgb);
                }
            }
        },
    );
    out
}

/// Applies tone adjustments, with black and white points shared by all `planes`.
fn adjust(planes: &mut [&mut Plane<f32>], a: &Adjust) {
    if a.is_identity() {
        return;
    }
    let sets: Vec<&[f32]> = planes.iter().map(|p| p.as_slice()).collect();
    let range = levels(&sets, a);
    for plane in planes.iter_mut() {
        let width = plane.width() as usize;
        let _ = try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS, |_, band| {
            apply(band, a, range);
            Ok::<(), ()>(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer};

    fn gradient(width: u32, height: u32) -> Image {
        let plane = Plane::from_fn(width, height, |x, _| x as f32 / (width - 1) as f32);
        Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap()
    }

    #[test]
    fn resolves_auto_and_shrinks() {
        let image = gradient(64, 16);
        let recipe = Recipe {
            pixel_size: 4,
            ..Recipe::default()
        };
        let mut stages = Vec::new();
        let out = render(&image, &recipe, &CancelToken::never(), &mut |s| stages.push(s)).unwrap();
        assert_eq!(out.mode, Mode::Tone);
        assert_eq!((out.indexed.width(), out.indexed.height()), (16, 4));
        assert_eq!(stages, [Stage::Resize, Stage::Prepare, Stage::Dither]);
        let color = Recipe {
            palette: Palette::named("pico-8").unwrap(),
            ..Recipe::default()
        };
        assert_eq!(
            render(&image, &color, &CancelToken::never(), &mut |_| ()).unwrap().mode,
            Mode::Color
        );
    }

    #[test]
    fn unknown_algorithm_and_cancel() {
        let image = gradient(8, 8);
        let recipe = Recipe {
            algorithm: "nope".into(),
            ..Recipe::default()
        };
        assert_eq!(
            render(&image, &recipe, &CancelToken::never(), &mut |_| ()).unwrap_err(),
            Error::UnknownAlgorithm("nope".into())
        );
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(render(&image, &Recipe::default(), &cancel, &mut |_| ()).is_err());
    }
}
