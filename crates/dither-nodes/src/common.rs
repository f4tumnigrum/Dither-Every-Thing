//! Pieces most quantizing nodes share: inputs at the working resolution, palettes from a port or a
//! parameter, and conversion to tones or colors.

use std::borrow::Cow;
use std::sync::Arc;

use dither_algo_filter::resize;
use dither_base::par::{BAND_ROWS, for_each_band_zip};
use dither_base::{Image, Layout, Plane, Transfer};
use dither_color::{Palette, Rgb8, Space};
use dither_graph::node::input;
use dither_graph::{EvalCx, NodeError, ParamSpec, Params, Value};

/// The parameter id of the dither scale.
pub const SCALE: &str = "scale";

/// The working size of a side for a scale: divided, rounded, at least 1.
pub fn work_size(side: u32, scale: u32) -> u32 {
    ((f64::from(side) / f64::from(scale.max(1))).round() as u32).max(1)
}

/// Input `i` as an image.
pub fn image<'v>(inputs: &'v [Option<Value>], i: usize, name: &str) -> Result<&'v Arc<Image>, NodeError> {
    input(inputs, i, name, Value::as_image)
}

/// The palette on input `port` if connected, else the palette parameter `param`.
pub fn palette(inputs: &[Option<Value>], port: usize, params: &Params, param: &str) -> Palette {
    match inputs.get(port).and_then(Option::as_ref).and_then(Value::as_palette) {
        Some(p) => (**p).clone(),
        None => params.palette(param),
    }
}

/// `scale`: each result pixel stands for `scale × scale` composition pixels.
pub fn scale_param() -> ParamSpec {
    ParamSpec::int(SCALE, "Pixel size", 1, 1, 64)
        .fixed()
        .describe("Quantize at 1/scale of the composition size; each result pixel stands for scale × scale.")
}

pub fn space_param() -> ParamSpec {
    ParamSpec::choice(
        "space",
        "Space",
        "srgb",
        &[
            ("srgb", "sRGB (gamma)"),
            ("linear", "Linear light"),
            ("oklab", "Perceptual (OKLab)"),
        ],
    )
    .describe("Where distances and tones are measured.")
}

pub fn space(params: &Params) -> Space {
    Space::from_name(params.str("space")).unwrap_or_default()
}

pub fn matte_param() -> ParamSpec {
    ParamSpec::color("matte", "Matte", Rgb8::WHITE).describe("What transparent pixels show.")
}

/// Straight color over a matte.
pub fn composite(planes: &[Plane<f32>], alpha: &Plane<f32>, matte: Rgb8) -> Vec<Plane<f32>> {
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

/// The color planes of `image` flattened over `matte` and resized to `width × height`. Borrows the
/// image's planes when nothing changes.
pub fn flatten(image: &Image, matte: Rgb8, width: u32, height: u32) -> Cow<'_, [Plane<f32>]> {
    let mut planes = Cow::Borrowed(image.color_planes());
    if let Some(alpha) = image.alpha() {
        planes = Cow::Owned(composite(&planes, alpha, matte));
    }
    if (width, height) == (image.width(), image.height()) {
        return planes;
    }
    Cow::Owned(planes.iter().map(|plane| resize(plane, width, height)).collect())
}

/// Input `i` flattened over the matte at `1/scale` of its size: computed once per input and scale,
/// so changing only dither settings does not resize again.
pub fn working(
    cx: &EvalCx<'_>,
    inputs: &[Option<Value>],
    i: usize,
    scale: u32,
    matte: Rgb8,
) -> Result<Arc<Image>, NodeError> {
    let source = image(inputs, i, "image")?;
    let (w, h) = (work_size(source.width(), scale), work_size(source.height(), scale));
    if (w, h) == (source.width(), source.height()) && source.alpha().is_none() {
        return Ok(source.clone());
    }
    let matte_bits = u64::from(matte.r) << 16 | u64::from(matte.g) << 8 | u64::from(matte.b);
    let value = cx.derive(i, "working", &[u64::from(w), u64::from(h), matte_bits], || {
        let planes = flatten(source, matte, w, h).into_owned();
        let layout = if planes.len() == 1 { Layout::Gray } else { Layout::Rgb };
        let image = Image::new(layout, Transfer::Linear, planes).map_err(NodeError::failed)?;
        Ok(Value::Image(Arc::new(image)))
    })?;
    value
        .as_image()
        .cloned()
        .ok_or_else(|| NodeError::failed("working image"))
}

fn blank(planes: &[Plane<f32>]) -> Plane<f32> {
    Plane::new(planes[0].width(), planes[0].height(), 0.0)
}

/// One plane of tones in `space`, `0..=1`, from gray or RGB planes in linear light.
pub fn tones(planes: &[Plane<f32>], space: Space) -> Plane<f32> {
    let mut out = blank(planes);
    let width = out.width() as usize;
    for_each_band_zip([out.as_mut_slice()], width, BAND_ROWS, |first, [band]| {
        for (i, row) in band.chunks_mut(width).enumerate() {
            let y = (first + i) as u32;
            if let [gray] = planes {
                for (out, &v) in row.iter_mut().zip(gray.row(y)) {
                    *out = space.tone_of_luminance(v).clamp(0.0, 1.0);
                }
            } else {
                let (r, g, b) = (planes[0].row(y), planes[1].row(y), planes[2].row(y));
                for (x, out) in row.iter_mut().enumerate() {
                    *out = space.tone([r[x], g[x], b[x]]).clamp(0.0, 1.0);
                }
            }
        }
    });
    out
}

/// Three planes of coordinates in `space` from gray or RGB planes in linear light, clamped to
/// sRGB's gamut.
pub fn colors(planes: &[Plane<f32>], space: Space) -> [Plane<f32>; 3] {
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
                    let at = |row: &[f32]| row[x].clamp(0.0, 1.0);
                    [*a, *b, *c] = space.color([at(source[0]), at(source[1]), at(source[2])]);
                }
            }
        },
    );
    out
}

/// An image from planes in linear light: gray for one plane, RGB for three, with alpha appended.
pub fn image_of(mut planes: Vec<Plane<f32>>, alpha: Option<Plane<f32>>) -> Result<Image, NodeError> {
    let layout = match (planes.len(), alpha.is_some()) {
        (1, false) => Layout::Gray,
        (1, true) => Layout::GrayAlpha,
        (3, false) => Layout::Rgb,
        (3, true) => Layout::Rgba,
        (n, _) => return Err(NodeError::failed(format!("{n} color planes"))),
    };
    planes.extend(alpha);
    Image::new(layout, Transfer::Linear, planes).map_err(NodeError::failed)
}

/// The color planes of an image as three planes, repeating gray.
pub fn rgb_planes(image: &Image) -> [Cow<'_, Plane<f32>>; 3] {
    match image.color_planes() {
        [gray] => [Cow::Borrowed(gray), Cow::Borrowed(gray), Cow::Borrowed(gray)],
        [r, g, b] => [Cow::Borrowed(r), Cow::Borrowed(g), Cow::Borrowed(b)],
        _ => unreachable!("images have one or three color planes"),
    }
}

/// The relative luminance of an image, one plane in linear light.
pub fn luminance(image: &Image) -> Plane<f32> {
    match image.color_planes() {
        [gray] => gray.clone(),
        planes => {
            let (r, g, b) = (&planes[0], &planes[1], &planes[2]);
            let data = r
                .as_slice()
                .iter()
                .zip(g.as_slice())
                .zip(b.as_slice())
                .map(|((r, g), b)| dither_color::luminance([*r, *g, *b]))
                .collect();
            Plane::from_vec(r.width(), r.height(), data).expect("same size")
        }
    }
}

/// A one-output result.
pub fn one(value: Value) -> Result<Vec<Value>, NodeError> {
    Ok(vec![value])
}

/// An image result.
pub fn image_out(image: Image) -> Result<Vec<Value>, NodeError> {
    one(Value::Image(Arc::new(image)))
}
