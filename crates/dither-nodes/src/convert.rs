//! `convert.*`: the explicit conversions between port types. Nothing converts implicitly, so a
//! result never loses its meaning by accident.

use std::sync::Arc;

use dither_base::{Bitmap1, Plane};
use dither_color::{Indexed, Rgb8};
use dither_graph::node::input;
use dither_graph::{FnNode, NodeError, NodeMeta, ParamSpec, PortType, Registry, RegistryError, Value};

use crate::common::{image, image_of, image_out, luminance, one, rgb_planes};

/// An indexed image as linear-light RGB at `scale` times its size: what a dither looks like.
pub fn indexed_to_planes(image: &Indexed, scale: u32) -> [Plane<f32>; 3] {
    let colors: Vec<[f32; 3]> = image.palette().colors().iter().map(|c| c.linear()).collect();
    let scale = scale.max(1);
    let indices = image.indices();
    let (w, h) = (indices.width() * scale, indices.height() * scale);
    [0, 1, 2].map(|c| Plane::from_fn(w, h, |x, y| colors[usize::from(indices.get(x / scale, y / scale))][c]))
}

fn upscale_param() -> ParamSpec {
    ParamSpec::bool("upscale", "Back to composition size", true)
        .describe("Enlarge by the pixel size so the result lines up with other images.")
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("convert.indexed_to_image", 1, "Indexed to image")
            .input("indexed", "Indexed", PortType::Indexed)
            .output("image", "Image", PortType::Image)
            .param(upscale_param()),
        |_, inputs, p| {
            let (image, scale) = input(inputs, 0, "indexed", |v| match v {
                Value::Indexed { image, scale } => Some((image, *scale)),
                _ => None,
            })?;
            let scale = if p.bool("upscale") { scale } else { 1 };
            image_out(image_of(indexed_to_planes(image, scale).to_vec(), None)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.bitmap_to_image", 1, "Bitmap to image")
            .input("bitmap", "Bitmap", PortType::Bitmap)
            .output("image", "Image", PortType::Image)
            .param(upscale_param()),
        |_, inputs, p| {
            let (bits, colors, scale) = input(inputs, 0, "bitmap", |v| match v {
                Value::Bitmap { bits, colors, scale } => Some((bits, *colors, *scale)),
                _ => None,
            })?;
            let scale = if p.bool("upscale") { scale.max(1) } else { 1 };
            let [off, on] = colors.map(Rgb8::linear);
            let (w, h) = (bits.width() * scale, bits.height() * scale);
            let planes = [0, 1, 2]
                .map(|c| Plane::from_fn(w, h, |x, y| if bits.get(x / scale, y / scale) { on[c] } else { off[c] }));
            image_out(image_of(planes.to_vec(), None)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.indexed_to_bitmap", 1, "Indexed to bitmap")
            .describe("Packs a two-color result a bit per pixel, for 1-bit exports and braille.")
            .input("indexed", "Indexed", PortType::Indexed)
            .output("bitmap", "Bitmap", PortType::Bitmap),
        |_, inputs, _| {
            let (image, scale) = input(inputs, 0, "indexed", |v| match v {
                Value::Indexed { image, scale } => Some((image, *scale)),
                _ => None,
            })?;
            let colors = image.palette().colors();
            if colors.len() > 2 {
                return Err(NodeError::failed("a bitmap holds two colors; this palette has more"));
            }
            let pair = [colors[0], *colors.get(1).unwrap_or(&colors[0])];
            one(Value::Bitmap {
                bits: Arc::new(Bitmap1::from_plane(image.indices())),
                colors: pair,
                scale,
            })
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.indexed_palette", 1, "Palette of result")
            .input("indexed", "Indexed", PortType::Indexed)
            .output("palette", "Palette", PortType::Palette),
        |_, inputs, _| {
            let image = input(inputs, 0, "indexed", |v| match v {
                Value::Indexed { image, .. } => Some(image),
                _ => None,
            })?;
            one(Value::Palette(Arc::new(image.palette().clone())))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.mask_to_image", 1, "Mask to image")
            .input("mask", "Mask", PortType::Mask)
            .output("image", "Image", PortType::Image),
        |_, inputs, _| {
            let mask = input(inputs, 0, "mask", Value::as_mask)?;
            image_out(image_of(vec![(**mask).clone()], None)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.image_to_mask", 1, "Image to mask")
            .input("image", "Image", PortType::Image)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::choice(
                "from",
                "From",
                "luminance",
                &[
                    ("luminance", "Luminance"),
                    ("alpha", "Alpha"),
                    ("red", "Red"),
                    ("green", "Green"),
                    ("blue", "Blue"),
                ],
            ))
            .param(ParamSpec::bool("invert", "Invert", false)),
        |_, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let mut mask = match p.str("from") {
                "alpha" => image
                    .alpha()
                    .cloned()
                    .unwrap_or_else(|| Plane::new(image.width(), image.height(), 1.0)),
                "red" => rgb_planes(image)[0].clone().into_owned(),
                "green" => rgb_planes(image)[1].clone().into_owned(),
                "blue" => rgb_planes(image)[2].clone().into_owned(),
                _ => luminance(image),
            };
            for v in mask.as_mut_slice() {
                *v = v.clamp(0.0, 1.0);
                if p.bool("invert") {
                    *v = 1.0 - *v;
                }
            }
            one(Value::Mask(Arc::new(mask)))
        },
    ))?;

    Ok(())
}
