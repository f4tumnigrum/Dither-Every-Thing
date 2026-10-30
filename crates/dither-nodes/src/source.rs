//! `source.*`: where images, palettes and signals enter a graph.

use std::sync::Arc;

use dither_algo_filter::resize_image;
use dither_base::{Image, Layout, Plane, Transfer, hash};
use dither_color::Rgb8;
use dither_graph::doc::AssetKind;
use dither_graph::{
    Capabilities, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Rational, Registry, RegistryError, Value,
};

use crate::common::{image_of, image_out, one};

/// How an image fills the composition.
pub fn fit_param() -> ParamSpec {
    ParamSpec::choice(
        "fit",
        "Fit",
        "contain",
        &[
            ("contain", "Contain"),
            ("cover", "Cover"),
            ("stretch", "Stretch"),
            ("none", "Native size"),
        ],
    )
}

/// `image` placed in a `width × height` frame by `fit`, transparent where it does not reach.
pub fn fit(image: &Image, fit: &str, width: u32, height: u32) -> Image {
    let (iw, ih) = (image.width(), image.height());
    if fit == "none" || (iw, ih) == (width, height) || width == 0 || height == 0 {
        return image.clone();
    }
    let (sx, sy) = (f64::from(width) / f64::from(iw), f64::from(height) / f64::from(ih));
    let s = match fit {
        "cover" => sx.max(sy),
        "stretch" => 0.0,
        _ => sx.min(sy),
    };
    let (w, h) = if s == 0.0 {
        (width, height)
    } else {
        (
            ((f64::from(iw) * s).round() as u32).max(1),
            ((f64::from(ih) * s).round() as u32).max(1),
        )
    };
    let scaled = resize_image(image, w, h);
    if (w, h) == (width, height) {
        return scaled;
    }
    let scaled = scaled.planes();
    // Centre in the frame, cropping what overflows and leaving the rest transparent.
    let (ox, oy) = (
        (i64::from(width) - i64::from(w)) / 2,
        (i64::from(height) - i64::from(h)) / 2,
    );
    let place = |p: &Plane<f32>| {
        Plane::from_fn(width, height, |x, y| {
            let (sx, sy) = (i64::from(x) - ox, i64::from(y) - oy);
            if sx >= 0 && sy >= 0 && sx < i64::from(w) && sy < i64::from(h) {
                p.get(sx as u32, sy as u32)
            } else {
                0.0
            }
        })
    };
    let color: Vec<Plane<f32>> = scaled[..image.layout().color_channels()].iter().map(place).collect();
    let alpha = match image.layout().has_alpha() {
        true => place(&scaled[scaled.len() - 1]),
        false => Plane::from_fn(width, height, |x, y| {
            let (sx, sy) = (i64::from(x) - ox, i64::from(y) - oy);
            if sx >= 0 && sy >= 0 && sx < i64::from(w) && sy < i64::from(h) {
                1.0
            } else {
                0.0
            }
        }),
    };
    image_of(color, Some(alpha)).expect("planes of one size")
}

fn solid(color: Rgb8, width: u32, height: u32) -> Image {
    let planes = color.linear().map(|v| Plane::new(width, height, v)).to_vec();
    Image::new(Layout::Rgb, Transfer::Linear, planes).expect("three planes")
}

/// Linear-light gradient stops sampled at `t`.
pub fn sample_gradient(stops: &[(f64, Rgb8)], t: f64) -> [f32; 3] {
    let Some(first) = stops.first() else {
        return [0.0; 3];
    };
    if t <= first.0 {
        return first.1.linear();
    }
    for w in stops.windows(2) {
        let ((a, ca), (b, cb)) = (w[0], w[1]);
        if t <= b {
            let u = if b > a { ((t - a) / (b - a)) as f32 } else { 1.0 };
            let (x, y) = (ca.linear(), cb.linear());
            return [0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * u);
        }
    }
    stops[stops.len() - 1].1.linear()
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("source.image", 1, "Image")
            .describe("A still image asset, fitted to the composition.")
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::asset("asset", "Image", &[AssetKind::Image]))
            .param(fit_param())
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let id = p.asset("asset").ok_or_else(|| NodeError::failed("no image chosen"))?;
            let image = cx.assets.image(id).map_err(NodeError::Failed)?;
            let (w, h) = cx.comp_size;
            image_out(fit(&image, p.str("fit"), w, h))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("source.video", 1, "Video")
            .describe("The frame of a video asset at the current time, offset and looped.")
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::asset("asset", "Video", &[AssetKind::Video]))
            .param(fit_param())
            .param(
                ParamSpec::float("offset", "Start at", 0.0, -36000.0, 36000.0).unit(dither_graph::param::Unit::Seconds),
            )
            .param(ParamSpec::float("speed", "Speed", 1.0, -16.0, 16.0))
            .param(ParamSpec::bool("loop", "Loop", true))
            .caps(Capabilities::GLOBAL.time_varying()),
        |cx, _, p| {
            let id = p.asset("asset").ok_or_else(|| NodeError::failed("no video chosen"))?;
            let mut t = cx.time.to_f64() * p.f64("speed") + p.f64("offset");
            if p.bool("loop")
                && let Some(info) = cx.assets.media_info(id)
            {
                let length = info.duration.to_f64();
                if length > 0.0 {
                    t = t.rem_euclid(length);
                }
            }
            let at = Rational::new((t * 1_000_000.0).round() as i64, 1_000_000).unwrap_or(Rational::ZERO);
            let frame = cx.assets.video_frame(id, at).map_err(NodeError::Failed)?;
            let (w, h) = cx.comp_size;
            image_out(fit(&frame, p.str("fit"), w, h))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("source.solid", 1, "Solid color")
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::color("color", "Color", Rgb8::new(128, 128, 128))),
        |cx, _, p| {
            let (w, h) = cx.comp_size;
            image_out(solid(p.color("color"), w, h))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("source.gradient", 1, "Gradient")
            .describe("A linear or radial gradient, for tests and backgrounds.")
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::gradient(
                "stops",
                "Colors",
                &[(0.0, Rgb8::BLACK), (1.0, Rgb8::WHITE)],
            ))
            .param(ParamSpec::names("shape", "Shape", "linear", &["linear", "radial"]))
            .param(ParamSpec::float("angle", "Angle", 0.0, -360.0, 360.0).unit(dither_graph::param::Unit::Degrees)),
        |cx, _, p| {
            let (w, h) = cx.comp_size;
            let stops = p.gradient("stops");
            let radial = p.str("shape") == "radial";
            let (sin, cos) = libm::sincos(p.f64("angle").to_radians());
            let (fw, fh) = (f64::from(w.max(1)), f64::from(h.max(1)));
            let mut planes = [0, 1, 2].map(|_| Plane::new(w, h, 0f32));
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = ((f64::from(x) + 0.5) / fw - 0.5, (f64::from(y) + 0.5) / fh - 0.5);
                    let t = if radial {
                        (u * u + v * v).sqrt() * 2.0
                    } else {
                        u * cos + v * sin + 0.5
                    };
                    let c = sample_gradient(&stops, t.clamp(0.0, 1.0));
                    for (plane, c) in planes.iter_mut().zip(c) {
                        plane.set(x, y, c);
                    }
                }
            }
            image_out(image_of(planes.to_vec(), None)?)
        },
    ))?;

    r.register(
        FnNode::new(
            NodeMeta::new("source.noise", 1, "Noise")
                .describe("Seeded white noise, gray, from the coordinate hash.")
                .output("image", "Image", PortType::Image)
                .param(ParamSpec::seed("seed", "Seed"))
                .param(ParamSpec::bool("animate", "Change every frame", false))
                .param(ParamSpec::float("scale", "Grain", 1.0, 1.0, 256.0).unit(dither_graph::param::Unit::Pixels))
                .caps(Capabilities::POINTWISE.seeded()),
            |cx, _, p| {
                let (w, h) = cx.comp_size;
                let seed = cx.seed_for(p.seed("seed"), p.bool("animate"));
                let grain = p.f64("scale").max(1.0);
                let plane = Plane::from_fn(w, h, |x, y| {
                    let (gx, gy) = ((f64::from(x) / grain) as u32, (f64::from(y) / grain) as u32);
                    hash::to_unit(hash::coord(seed, gx, gy, 0))
                });
                image_out(image_of(vec![plane], None)?)
            },
        )
        .varies(|p: &Params| p.bool("animate")),
    )?;

    r.register(FnNode::new(
        NodeMeta::new("source.palette", 1, "Palette")
            .describe("A palette: built in, typed in or from a file.")
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::palette("palette", "Palette", "1bit")),
        |_, _, p| one(Value::Palette(Arc::new(p.palette("palette")))),
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("source.value", 1, "Value")
            .describe("A number to drive parameters with.")
            .output("value", "Value", PortType::Signal)
            .param(ParamSpec::float("value", "Value", 0.0, -1e6, 1e6)),
        |_, _, p| one(Value::Signal(dither_graph::Signal::Scalar(p.f64("value")))),
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("source.color", 1, "Color value")
            .output("color", "Color", PortType::Signal)
            .param(ParamSpec::color("color", "Color", Rgb8::WHITE)),
        |_, _, p| one(Value::Signal(dither_graph::Signal::Color(p.color("color").linear()))),
    ))?;

    Ok(())
}
