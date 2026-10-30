//! `filter.*`, `edge.*`, `geom.*` and `resize.*`: blurs and denoisers, edges and structure,
//! geometry and resampling, over `dither_algo_filter`.
//!
//! Images may carry straight alpha. Blurs and resampling work on color premultiplied by alpha and
//! divide it out afterwards, so transparent pixels do not bleed their color into their
//! neighbours. Edge and structure nodes work on the perceptual tone (sRGB-encoded luminance) over
//! black. Flow fields follow the engine's convention: an RGB image holding the x and y of a unit
//! direction and a strength or coherence in `0..=1`.
//!
//! Neighbourhood nodes declare the largest radius they can read in their capabilities and the
//! radius for their actual parameters through `input_roi`, so tiles get the halo they need (§7.7).

use dither_algo_filter::{
    self as algo, Anisotropic, Denoise, Edge, Etf, Filter, Homography, Interp, Morph, Shape, Xdog,
};
use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{Image, Layout, Plane, Rect, Transfer};
use dither_color::Space;
use dither_color::transfer::{linear_to_srgb, srgb_to_linear};
use dither_graph::node::{RoiNeed, input, optional};
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, EvalCx, EvalFn, FnNode, NodeDef, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry,
    RegistryError, Value,
};
use serde_json::json;

use crate::common::{image, image_of, image_out, one, tones};

/// A node whose input region depends on its parameters: a blur reads further for a larger sigma.
struct Reach<F> {
    node: FnNode<F>,
    reach: fn(Rect, &Params) -> RoiNeed,
}

impl<F: EvalFn> NodeDef for Reach<F> {
    fn meta(&self) -> &NodeMeta {
        self.node.meta()
    }

    fn eval(&self, cx: &mut EvalCx<'_>, inputs: &[Option<Value>], params: &Params) -> Result<Vec<Value>, NodeError> {
        self.node.eval(cx, inputs, params)
    }

    fn input_roi(&self, out: Rect, params: &Params) -> RoiNeed {
        (self.reach)(out, params)
    }
}

fn reach<F: EvalFn>(meta: NodeMeta, reach: fn(Rect, &Params) -> RoiNeed, eval: F) -> Reach<F> {
    Reach {
        node: FnNode::new(meta, eval),
        reach,
    }
}

/// A halo of `pixels`, rounded up.
fn grow(pixels: f64) -> RoiNeed {
    RoiNeed::Grow(pixels.ceil().clamp(0.0, f64::from(u32::MAX)) as u32)
}

/// How far a Gaussian of `sigma` reads: its kernel reaches `⌈3σ⌉`.
fn gauss_reach(sigma: f64) -> f64 {
    if sigma <= 0.0 {
        0.0
    } else {
        (3.0 * sigma).ceil().max(1.0)
    }
}

/// Changes every sample of `plane` by `f`, in parallel bands.
fn map_in_place(plane: &mut Plane<f32>, f: impl Fn(f32) -> f32 + Sync + Send) {
    let width = plane.width() as usize;
    let _ = try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS * 4, |_, band| {
        for v in band {
            *v = f(*v);
        }
        Ok::<(), ()>(())
    });
}

/// The planes of `image` with color multiplied by alpha; alpha, if any, last.
fn premultiply(image: &Image) -> Vec<Plane<f32>> {
    let mut planes = image.planes().to_vec();
    if let Some(alpha) = image.alpha() {
        let colors = image.layout().color_channels();
        for plane in &mut planes[..colors] {
            for (c, a) in plane.as_mut_slice().iter_mut().zip(alpha.as_slice()) {
                *c *= a;
            }
        }
    }
    planes
}

/// Divides premultiplied color by alpha, after clamping alpha to `0..=1`. Fully transparent pixels
/// become black.
fn divide_alpha(planes: &mut [Plane<f32>], alpha: &mut Plane<f32>) {
    map_in_place(alpha, |a| a.clamp(0.0, 1.0));
    for plane in planes {
        for (c, &a) in plane.as_mut_slice().iter_mut().zip(alpha.as_slice()) {
            *c = if a > 0.0 { *c / a } else { 0.0 };
        }
    }
}

/// An image like `like` from premultiplied planes.
fn unpremultiply(like: &Image, mut planes: Vec<Plane<f32>>) -> Result<Image, NodeError> {
    if like.layout().has_alpha() {
        let mut alpha = planes.pop().ok_or_else(|| NodeError::failed("no alpha plane"))?;
        divide_alpha(&mut planes, &mut alpha);
        planes.push(alpha);
    }
    Image::new(like.layout(), like.transfer(), planes).map_err(NodeError::failed)
}

/// An image with `transfer` from one or three color planes and optional alpha.
fn assemble(transfer: Transfer, mut planes: Vec<Plane<f32>>, alpha: Option<Plane<f32>>) -> Result<Image, NodeError> {
    let layout = match (planes.len(), alpha.is_some()) {
        (1, false) => Layout::Gray,
        (1, true) => Layout::GrayAlpha,
        (3, false) => Layout::Rgb,
        (3, true) => Layout::Rgba,
        (n, _) => return Err(NodeError::failed(format!("{n} color planes"))),
    };
    planes.extend(alpha);
    Image::new(layout, transfer, planes).map_err(NodeError::failed)
}

/// `f` applied to each plane of `image`, premultiplied when `premultiplied` (blurs) and straight
/// otherwise (morphology). Checks for cancellation between planes.
fn per_plane(
    cx: &EvalCx<'_>,
    image: &Image,
    premultiplied: bool,
    f: impl Fn(&Plane<f32>) -> Result<Plane<f32>, NodeError>,
) -> Result<Image, NodeError> {
    let planes = if premultiplied {
        premultiply(image)
    } else {
        image.planes().to_vec()
    };
    let mut out = Vec::with_capacity(planes.len());
    for plane in &planes {
        cx.check()?;
        out.push(f(plane)?);
    }
    if premultiplied {
        unpremultiply(image, out)
    } else {
        Image::new(image.layout(), image.transfer(), out).map_err(NodeError::failed)
    }
}

/// `f` applied to all planes of `image` together, premultiplied, the color sRGB-encoded first when
/// `perceptual` so value differences match what people see. Alpha comes last.
fn joint(
    image: &Image,
    perceptual: bool,
    f: impl FnOnce(&[&Plane<f32>]) -> Result<Vec<Plane<f32>>, NodeError>,
) -> Result<Image, NodeError> {
    let mut planes = premultiply(image);
    let colors = image.layout().color_channels();
    if perceptual {
        for plane in &mut planes[..colors] {
            map_in_place(plane, linear_to_srgb);
        }
    }
    let refs: Vec<&Plane<f32>> = planes.iter().collect();
    let mut out = f(&refs)?;
    if perceptual {
        for plane in &mut out[..colors] {
            map_in_place(plane, srgb_to_linear);
        }
    }
    unpremultiply(image, out)
}

/// `space`: where range filters measure differences.
fn space_param() -> ParamSpec {
    ParamSpec::choice(
        "space",
        "Compare in",
        "srgb",
        &[("srgb", "Perceptual (sRGB)"), ("linear", "Linear light")],
    )
    .describe("Where differences between pixels are measured. Perceptual treats shadows and highlights alike.")
}

fn perceptual(p: &Params) -> bool {
    p.str("space") != "linear"
}

/// The perceptual tone of an image for finding edges: sRGB-encoded luminance, over black where
/// transparent.
fn edge_tone(image: &Image) -> Plane<f32> {
    let mut tone = tones(image.color_planes(), Space::Srgb);
    if let Some(alpha) = image.alpha() {
        for (t, a) in tone.as_mut_slice().iter_mut().zip(alpha.as_slice()) {
            *t *= a.clamp(0.0, 1.0);
        }
    }
    tone
}

/// A gray image in linear light from tones in `0..=1`.
fn tone_image(mut tone: Plane<f32>) -> Result<Vec<Value>, NodeError> {
    map_in_place(&mut tone, srgb_to_linear);
    image_out(image_of(vec![tone], None)?)
}

/// A flow-field image from direction x, direction y and strength.
fn flow_out([x, y, s]: [Plane<f32>; 3]) -> Result<Image, NodeError> {
    image_of(vec![x, y, s], None)
}

fn morph_params() -> [ParamSpec; 3] {
    [
        ParamSpec::choice(
            "operation",
            "Operation",
            "dilate",
            &[
                ("erode", "Erode (shrink bright)"),
                ("dilate", "Dilate (grow bright)"),
                ("open", "Open (remove specks)"),
                ("close", "Close (fill gaps)"),
            ],
        ),
        ParamSpec::int("radius", "Radius", 1, 0, 64).unit(Unit::Pixels),
        ParamSpec::choice("shape", "Shape", "square", &[("square", "Square"), ("disc", "Disc")]),
    ]
}

fn morph_of(p: &Params) -> (Morph, u32, Shape) {
    let op = match p.str("operation") {
        "erode" => Morph::Erode,
        "open" => Morph::Open,
        "close" => Morph::Close,
        _ => Morph::Dilate,
    };
    let shape = if p.str("shape") == "disc" {
        Shape::Disc
    } else {
        Shape::Square
    };
    (op, p.u32("radius"), shape)
}

fn morph_reach(_: Rect, p: &Params) -> RoiNeed {
    let (op, radius, _) = morph_of(p);
    let passes = if matches!(op, Morph::Open | Morph::Close) { 2 } else { 1 };
    RoiNeed::Grow(radius * passes)
}

fn interp_param() -> ParamSpec {
    ParamSpec::choice(
        "interpolation",
        "Interpolation",
        "bilinear",
        &[("nearest", "Nearest"), ("bilinear", "Bilinear"), ("bicubic", "Bicubic")],
    )
}

fn interp_of(p: &Params) -> Interp {
    match p.str("interpolation") {
        "nearest" => Interp::Nearest,
        "bicubic" => Interp::Bicubic,
        _ => Interp::Bilinear,
    }
}

fn outside_param() -> ParamSpec {
    ParamSpec::choice(
        "outside",
        "Outside",
        "transparent",
        &[
            ("transparent", "Transparent"),
            ("extend", "Extend the edge"),
            ("wrap", "Wrap around"),
            ("mirror", "Mirror"),
        ],
    )
    .describe("What shows where the result reaches past the image.")
}

/// Warps every plane of `image` with `warp`, which takes a plane and the edge rule. With a
/// transparent outside the image gains alpha where the result reaches past it; the alpha is dropped
/// again when nothing turned out transparent.
fn warp_image(
    cx: &EvalCx<'_>,
    image: &Image,
    p: &Params,
    warp: impl Fn(&Plane<f32>, Edge) -> Plane<f32>,
) -> Result<Image, NodeError> {
    let edge = match p.str("outside") {
        "extend" => Edge::Clamp,
        "wrap" => Edge::Wrap,
        "mirror" => Edge::Mirror,
        _ => Edge::Constant(0.0),
    };
    let had_alpha = image.alpha().is_some();
    let mut planes = premultiply(image);
    if !had_alpha && matches!(edge, Edge::Constant(_)) {
        planes.push(Plane::new(image.width(), image.height(), 1.0));
    }
    let mut out = Vec::with_capacity(planes.len());
    for plane in &planes {
        cx.check()?;
        out.push(warp(plane, edge));
    }
    if out.len() == image.layout().color_channels() {
        return Image::new(image.layout(), image.transfer(), out).map_err(NodeError::failed);
    }
    let mut alpha = out.pop().expect("an alpha plane");
    divide_alpha(&mut out, &mut alpha);
    let keep = had_alpha || alpha.as_slice().iter().any(|&a| a < 1.0);
    assemble(image.transfer(), out, keep.then_some(alpha))
}

/// Every plane of an image the same size-changing way, premultiplied.
fn resized(cx: &EvalCx<'_>, image: &Image, f: impl Fn(&Plane<f32>) -> Plane<f32>) -> Result<Image, NodeError> {
    let planes = premultiply(image);
    let mut out = Vec::with_capacity(planes.len());
    for plane in &planes {
        cx.check()?;
        out.push(f(plane));
    }
    unpremultiply(image, out)
}

/// The largest result side the size-changing nodes make.
const MAX_SIDE: u32 = 32_768;

fn check_size(width: u32, height: u32) -> Result<(), NodeError> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(NodeError::failed(format!(
            "a {width}×{height} result is outside 1 to {MAX_SIDE} pixels a side"
        )));
    }
    Ok(())
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_filters(r)?;
    register_edges(r)?;
    register_geometry(r)?;
    register_resizing(r)
}

fn register_filters(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(reach(
        NodeMeta::new("filter.blur", 1, "Gaussian blur")
            .describe("A Gaussian blur. Transparent pixels do not bleed into opaque ones.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(
                ParamSpec::float("sigma", "Radius (σ)", 2.0, 0.0, 100.0)
                    .unit(Unit::Pixels)
                    .log(),
            )
            .caps(Capabilities::neighborhood(300)),
        |_, p| grow(gauss_reach(p.f64("sigma"))),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let sigma = p.f32("sigma");
            image_out(per_plane(cx, image, true, |plane| Ok(algo::blur(plane, sigma)))?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.box_blur", 1, "Box blur")
            .describe("The mean of a square around each pixel; repeated passes approach a Gaussian. Constant cost whatever the radius.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("radius", "Radius", 2, 0, 200).unit(Unit::Pixels))
            .param(ParamSpec::int("passes", "Passes", 1, 1, 3))
            .caps(Capabilities::neighborhood(600)),
        |_, p| RoiNeed::Grow(p.u32("radius") * p.u32("passes")),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (radius, passes) = (p.u32("radius"), p.u32("passes"));
            image_out(per_plane(cx, image, true, |plane| {
                let mut out = algo::box_blur(plane, radius);
                for _ in 1..passes {
                    out = algo::box_blur(&out, radius);
                }
                Ok(out)
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.bilateral", 1, "Bilateral")
            .describe(
                "Smooths while keeping edges: neighbours count less the more they differ (Tomasi and Manduchi 1998).",
            )
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::float("sigma_space", "Radius (σ)", 3.0, 0.5, 30.0).unit(Unit::Pixels))
            .param(
                ParamSpec::float("sigma_range", "Edge threshold", 0.1, 0.001, 1.0)
                    .log()
                    .describe("Differences well below this are smoothed; well above, kept."),
            )
            .param(space_param())
            .caps(Capabilities::neighborhood(60)),
        |_, p| grow(2.0 * p.f64("sigma_space")),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (space, range) = (p.f32("sigma_space"), p.f32("sigma_range"));
            image_out(joint(image, perceptual(p), |planes| {
                Ok(algo::bilateral(planes, space, range, cx.cancel)?)
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.guided", 1, "Guided filter")
            .describe("Edge-preserving smoothing that follows the edges of a guide image, or of the image itself (He, Sun and Tang 2010).")
            .input("image", "Image", PortType::Image)
            .optional_input("guide", "Guide", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("radius", "Radius", 4, 1, 64).unit(Unit::Pixels))
            .param(
                ParamSpec::float("epsilon", "Smoothing", 0.01, 0.000_01, 1.0)
                    .log()
                    .describe("Larger smooths across weaker edges."),
            )
            .caps(Capabilities::neighborhood(128)),
        |_, p| RoiNeed::Grow(2 * p.u32("radius")),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let guide = optional(inputs, 1, Value::as_image).unwrap_or(image);
            if (guide.width(), guide.height()) != (image.width(), image.height()) {
                return Err(NodeError::failed("the guide must be the size of the image"));
            }
            let tone = edge_tone(guide);
            let (radius, eps) = (p.u32("radius"), p.f32("epsilon"));
            image_out(per_plane(cx, image, true, |plane| Ok(algo::guided(plane, &tone, radius, eps)))?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.median", 1, "Median")
            .describe("The median of a square around each pixel: removes specks and keeps edges.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("radius", "Radius", 1, 1, i64::from(algo::MEDIAN_MAX_RADIUS)).unit(Unit::Pixels))
            .caps(Capabilities::neighborhood(algo::MEDIAN_MAX_RADIUS)),
        |_, p| RoiNeed::Grow(p.u32("radius")),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let radius = p.u32("radius");
            image_out(per_plane(cx, image, true, |plane| {
                Ok(algo::median(plane, radius, cx.cancel)?)
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.kuwahara", 1, "Kuwahara")
            .describe("A painterly filter: flat patches with sharp boundaries. Anisotropic strokes follow the image's structure (Kyprianidis et al. 2009).")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "mode",
                "Mode",
                "anisotropic",
                &[("classic", "Classic"), ("anisotropic", "Anisotropic")],
            ))
            .param(ParamSpec::int("radius", "Radius", 4, 1, 32).unit(Unit::Pixels))
            .param(
                ParamSpec::float("sharpness", "Sharpness", 8.0, 1.0, 16.0)
                    .when("mode", &[json!("anisotropic")])
                    .describe("How strongly the calmest parts of the neighbourhood win."),
            )
            .param(
                ParamSpec::float("alpha", "Roundness", 1.0, 0.1, 10.0)
                    .log()
                    .when("mode", &[json!("anisotropic")])
                    .describe("Smaller lets strokes stretch further along edges."),
            )
            .param(
                ParamSpec::float("tensor_sigma", "Structure smoothing", 2.0, 0.0, 10.0)
                    .unit(Unit::Pixels)
                    .when("mode", &[json!("anisotropic")]),
            )
            .param(space_param())
            .caps(Capabilities::neighborhood(2 * 32 + 1 + 30)),
        |_, p| {
            let r = f64::from(p.u32("radius"));
            if p.str("mode") == "classic" {
                grow(r)
            } else {
                grow(2.0 * r + 1.0 + gauss_reach(p.f64("tensor_sigma")))
            }
        },
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let radius = p.u32("radius");
            let anisotropic = p.str("mode") != "classic";
            let settings = Anisotropic {
                radius: radius as f32,
                sharpness: p.f32("sharpness"),
                alpha: p.f32("alpha"),
                tensor_sigma: p.f32("tensor_sigma"),
            };
            image_out(joint(image, perceptual(p), |planes| {
                Ok(if anisotropic {
                    algo::anisotropic_kuwahara(planes, &settings, cx.cancel)?
                } else {
                    algo::kuwahara(planes, radius, cx.cancel)?
                })
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.unsharp", 1, "Unsharp mask")
            .describe("Sharpens by adding back the difference from a blur; keeps edges that dots would smear.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(
                ParamSpec::float("sigma", "Radius (σ)", 1.0, 0.1, 50.0)
                    .unit(Unit::Pixels)
                    .log(),
            )
            .param(ParamSpec::float("amount", "Amount", 0.5, 0.0, 5.0))
            .caps(Capabilities::neighborhood(150)),
        |_, p| grow(gauss_reach(p.f64("sigma"))),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (sigma, amount) = (p.f32("sigma"), p.f32("amount"));
            image_out(per_plane(cx, image, true, |plane| {
                let mut out = plane.clone();
                algo::unsharp(&mut out, sigma, amount);
                Ok(out)
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.denoise", 1, "Denoise")
            .describe("Non-local means: averages pixels whose surroundings look alike (Buades, Coll and Morel 2005).")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(
                ParamSpec::float("strength", "Strength", 0.08, 0.001, 1.0)
                    .log()
                    .describe("How different patches may be and still average."),
            )
            .param(ParamSpec::int("search", "Search radius", 3, 1, 10).unit(Unit::Pixels))
            .param(ParamSpec::int("patch", "Patch radius", 1, 0, 3).unit(Unit::Pixels))
            .param(space_param())
            .caps(Capabilities::neighborhood(13)),
        |_, p| RoiNeed::Grow(p.u32("search") + p.u32("patch")),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let settings = Denoise {
                strength: p.f32("strength"),
                search: p.u32("search"),
                patch: p.u32("patch"),
            };
            image_out(joint(image, perceptual(p), |planes| {
                Ok(algo::denoise(planes, &settings, cx.cancel)?)
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.morphology", 1, "Morphology")
            .describe("Erode, dilate, open or close each channel of an image.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .params(morph_params())
            .caps(Capabilities::neighborhood(128)),
        morph_reach,
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (op, radius, shape) = morph_of(p);
            image_out(per_plane(cx, image, false, |plane| {
                Ok(algo::morphology(plane, op, radius, shape))
            })?)
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.morphology_mask", 1, "Mask morphology")
            .describe("Erode, dilate, open or close a mask.")
            .input("mask", "Mask", PortType::Mask)
            .output("mask", "Mask", PortType::Mask)
            .params(morph_params())
            .caps(Capabilities::neighborhood(128)),
        morph_reach,
        |cx, inputs, p| {
            let mask = input(inputs, 0, "mask", Value::as_mask)?;
            let (op, radius, shape) = morph_of(p);
            cx.check()?;
            one(Value::Mask(std::sync::Arc::new(algo::morphology(
                mask, op, radius, shape,
            ))))
        },
    ))?;

    r.register(reach(
        NodeMeta::new("filter.etf", 1, "Edge tangent flow")
            .describe("Directions along the edges, smoothed so they flow coherently (Kang, Lee and Chui 2007). A flow field for hatching, flow lines and edge-aware text.")
            .input("image", "Image", PortType::Image)
            .output("flow", "Flow field", PortType::Image)
            .param(ParamSpec::float("sigma", "Pre-blur (σ)", 1.0, 0.0, 10.0).unit(Unit::Pixels))
            .param(ParamSpec::int("radius", "Radius", 5, 1, 16).unit(Unit::Pixels))
            .param(ParamSpec::int("iterations", "Iterations", 3, 0, 10))
            .param(
                ParamSpec::float("eta", "Edge pull", 1.0, 0.0, 5.0)
                    .describe("How much stronger edges steer the directions of weaker ones."),
            )
            .caps(Capabilities::neighborhood(31 + 1 + 160)),
        |_, p| {
            grow(gauss_reach(p.f64("sigma")) + 1.0 + f64::from(p.u32("radius") * p.u32("iterations")))
        },
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let tone = edge_tone(image);
            let sigma = p.f32("sigma");
            let tone = if sigma > 0.0 { algo::blur(&tone, sigma) } else { tone };
            cx.check()?;
            let settings = Etf {
                radius: p.u32("radius"),
                iterations: p.u32("iterations"),
                eta: p.f32("eta"),
            };
            image_out(flow_out(algo::etf(&tone, &settings, cx.cancel)?)?)
        },
    ))?;
    Ok(())
}

fn register_edges(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("edge.sobel", 1, "Sobel")
            .describe("Gradient magnitude, and the gradient as a flow field.")
            .input("image", "Image", PortType::Image)
            .output("magnitude", "Magnitude", PortType::Image)
            .output("flow", "Flow field", PortType::Image)
            .param(ParamSpec::choice(
                "operator",
                "Operator",
                "sobel",
                &[("sobel", "Sobel"), ("scharr", "Scharr")],
            ))
            .param(
                ParamSpec::choice(
                    "direction",
                    "Flow direction",
                    "tangent",
                    &[("tangent", "Along edges"), ("gradient", "Across edges (uphill)")],
                )
                .describe("Whether the flow field runs along edges or across them towards the lighter side."),
            )
            .param(ParamSpec::float("gain", "Gain", 1.0, 0.1, 10.0).log())
            .caps(Capabilities::neighborhood(1)),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let operator = if p.str("operator") == "scharr" {
                algo::Operator::Scharr
            } else {
                algo::Operator::Sobel
            };
            let tone = edge_tone(image);
            cx.check()?;
            let [gx, gy] = algo::gradient(&tone, operator);
            let gain = p.f32("gain");
            let along = p.str("direction") != "gradient";
            let (w, h) = (tone.width(), tone.height());
            let mut magnitude = Plane::new(w, h, 0.0f32);
            let mut flow = [
                Plane::new(w, h, 1.0f32),
                Plane::new(w, h, 0.0f32),
                Plane::new(w, h, 0.0f32),
            ];
            let [fx, fy, strength] = &mut flow;
            for (i, (&x, &y)) in gx.as_slice().iter().zip(gy.as_slice()).enumerate() {
                let n = (x * x + y * y).sqrt();
                // A full step from black to white has a gradient of 1/2 per pixel.
                let s = 2.0 * n;
                magnitude.as_mut_slice()[i] = (s * gain).clamp(0.0, 1.0);
                strength.as_mut_slice()[i] = s.min(1.0);
                if n > 0.0 {
                    let (dx, dy) = if along { (-y / n, x / n) } else { (x / n, y / n) };
                    fx.as_mut_slice()[i] = dx;
                    fy.as_mut_slice()[i] = dy;
                }
            }
            map_in_place(&mut magnitude, srgb_to_linear);
            Ok(vec![
                Value::Image(std::sync::Arc::new(image_of(vec![magnitude], None)?)),
                Value::Image(std::sync::Arc::new(flow_out(flow)?)),
            ])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("edge.canny", 1, "Canny")
            .describe("Thin, connected edges (Canny 1986) as a mask.")
            .input("image", "Image", PortType::Image)
            .output("mask", "Edges", PortType::Mask)
            .param(ParamSpec::float("sigma", "Smoothing (σ)", 1.4, 0.0, 10.0).unit(Unit::Pixels))
            .param(
                ParamSpec::float("low", "Low threshold", 0.05, 0.0, 1.0)
                    .describe("Weaker edges are kept only where they connect to strong ones."),
            )
            .param(
                ParamSpec::float("high", "High threshold", 0.15, 0.0, 1.0)
                    .describe("Edges at least this strong are always kept. A full black-to-white step is about 0.4."),
            )
            // Hysteresis follows edges arbitrarily far, so the whole input matters.
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let tone = edge_tone(image);
            cx.check()?;
            let (low, high) = (p.f32("low"), p.f32("high"));
            let edges = algo::canny(&tone, p.f32("sigma"), low.min(high), high);
            one(Value::Mask(std::sync::Arc::new(edges)))
        },
    ))?;

    r.register(reach(
        NodeMeta::new("edge.dog", 1, "Difference of Gaussians")
            .describe("Lines on the dark side of edges (Winnemöller et al. 2006), or the raw band-pass difference.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "output",
                "Output",
                "lines",
                &[("lines", "Lines"), ("raw", "Raw difference")],
            ))
            .param(ParamSpec::float("sigma", "Scale (σ)", 1.0, 0.1, 20.0).unit(Unit::Pixels))
            .param(ParamSpec::float("k", "Ratio", 1.6, 1.01, 10.0))
            .param(ParamSpec::float("tau", "Sensitivity (τ)", 0.98, 0.5, 1.5))
            .param(ParamSpec::float("epsilon", "Threshold", 0.0, -1.0, 1.0).when("output", &[json!("lines")]))
            .param(
                ParamSpec::float("phi", "Hardness", 100.0, 0.1, 1000.0)
                    .log()
                    .when("output", &[json!("lines")]),
            )
            .caps(Capabilities::neighborhood(600)),
        |_, p| grow(gauss_reach(p.f64("sigma") * p.f64("k"))),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let tone = edge_tone(image);
            cx.check()?;
            let (sigma, k, tau) = (p.f32("sigma"), p.f32("k"), p.f32("tau"));
            if p.str("output") == "raw" {
                return image_out(image_of(vec![algo::dog(&tone, sigma, k, tau)], None)?);
            }
            tone_image(algo::dog_lines(&tone, sigma, k, tau, p.f32("epsilon"), p.f32("phi")))
        },
    ))?;

    r.register(reach(
        NodeMeta::new("edge.xdog", 1, "XDoG")
            .describe("The extended difference of Gaussians (Winnemöller, Kyprianidis and Olsen 2012): ink lines and dark masses on white.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::float("sigma", "Scale (σ)", 1.0, 0.1, 20.0).unit(Unit::Pixels))
            .param(ParamSpec::float("k", "Ratio", 1.6, 1.01, 10.0))
            .param(ParamSpec::float("p", "Sharpening", 20.0, 0.0, 200.0))
            .param(ParamSpec::float("epsilon", "Threshold", 0.5, -1.0, 2.0))
            .param(ParamSpec::float("phi", "Hardness", 10.0, 0.1, 1000.0).log())
            .caps(Capabilities::neighborhood(600)),
        |_, p| grow(gauss_reach(p.f64("sigma") * p.f64("k"))),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let tone = edge_tone(image);
            cx.check()?;
            let settings = Xdog {
                sigma: p.f32("sigma"),
                k: p.f32("k"),
                p: p.f32("p"),
                epsilon: p.f32("epsilon"),
                phi: p.f32("phi"),
            };
            tone_image(algo::xdog(&tone, &settings))
        },
    ))?;

    r.register(reach(
        NodeMeta::new("edge.structure_tensor", 1, "Structure tensor")
            .describe("The local orientation from the smoothed structure tensor, as a flow field: directions along edges, and how strongly oriented each place is.")
            .input("image", "Image", PortType::Image)
            .output("flow", "Flow field", PortType::Image)
            .param(ParamSpec::float("sigma", "Smoothing (σ)", 2.0, 0.0, 20.0).unit(Unit::Pixels))
            .caps(Capabilities::neighborhood(61)),
        |_, p| grow(1.0 + gauss_reach(p.f64("sigma"))),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let mut planes: Vec<Plane<f32>> = image.color_planes().to_vec();
            for plane in &mut planes {
                map_in_place(plane, |v| linear_to_srgb(v.clamp(0.0, 1.0)));
            }
            if let Some(alpha) = image.alpha() {
                for plane in &mut planes {
                    for (v, a) in plane.as_mut_slice().iter_mut().zip(alpha.as_slice()) {
                        *v *= a.clamp(0.0, 1.0);
                    }
                }
            }
            cx.check()?;
            let refs: Vec<&Plane<f32>> = planes.iter().collect();
            let tensor = algo::structure_tensor(&refs, p.f32("sigma"));
            image_out(flow_out(algo::tangent(&tensor))?)
        },
    ))?;
    Ok(())
}

fn register_geometry(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(reach(
        NodeMeta::new("geom.crop", 1, "Crop")
            .describe("A rectangle of the image. A width or height of 0 reaches to the far edge.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("x", "Left", 0, 0, i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .param(ParamSpec::int("y", "Top", 0, 0, i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .param(ParamSpec::int("width", "Width", 0, 0, i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .param(ParamSpec::int("height", "Height", 0, 0, i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .caps(Capabilities::GLOBAL),
        |out, p| {
            RoiNeed::Region(Rect::new(
                out.x.saturating_add(p.u32("x")),
                out.y.saturating_add(p.u32("y")),
                out.width,
                out.height,
            ))
        },
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (x, y) = (p.u32("x"), p.u32("y"));
            let side = |v: u32, from: u32, total: u32| if v == 0 { total.saturating_sub(from) } else { v };
            let rect = Rect::new(
                x,
                y,
                side(p.u32("width"), x, image.width()),
                side(p.u32("height"), y, image.height()),
            );
            let mut planes = Vec::with_capacity(image.planes().len());
            for plane in image.planes() {
                cx.check()?;
                planes
                    .push(algo::crop(plane, rect).ok_or_else(|| NodeError::failed("the crop lies outside the image"))?);
            }
            image_out(Image::new(image.layout(), image.transfer(), planes).map_err(NodeError::failed)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("geom.flip", 1, "Flip")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::bool("horizontal", "Left to right", true))
            .param(ParamSpec::bool("vertical", "Top to bottom", false))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (h, v) = (p.bool("horizontal"), p.bool("vertical"));
            image_out(per_plane(cx, image, false, |plane| Ok(algo::flip(plane, h, v)))?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("geom.rotate", 1, "Rotate")
            .describe("Turns the image counterclockwise about its centre. Quarter turns with nearest sampling move pixels exactly.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::float("angle", "Angle", 0.0, -360.0, 360.0).unit(Unit::Degrees))
            .param(interp_param())
            .param(ParamSpec::bool("expand", "Grow to fit", false).describe("Grow the canvas to hold the whole rotated image."))
            .param(outside_param())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (angle, interp, expand) = (p.f64("angle"), interp_of(p), p.bool("expand"));
            let (w, h) = algo::rotated_size(image.width(), image.height(), angle, expand);
            check_size(w, h)?;
            image_out(warp_image(cx, image, p, |plane, edge| algo::rotate(plane, angle, interp, expand, edge))?)
        },
    ))?;

    let corner = |id: &str, label: &str, at: [f64; 2]| {
        ParamSpec::vec2(id, label, at, -2.0, 3.0).describe("In fractions of the image's width and height.")
    };
    r.register(FnNode::new(
        NodeMeta::new("geom.perspective", 1, "Perspective")
            .describe("A perspective warp from four corners: move the image's corners to four points, or straighten the quadrilateral those points mark.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "mode",
                "Mode",
                "place",
                &[("place", "Move the corners to the points"), ("rectify", "Straighten the points")],
            ))
            .param(corner("top_left", "Top left", [0.0, 0.0]))
            .param(corner("top_right", "Top right", [1.0, 0.0]))
            .param(corner("bottom_right", "Bottom right", [1.0, 1.0]))
            .param(corner("bottom_left", "Bottom left", [0.0, 1.0]))
            .param(interp_param())
            .param(outside_param())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (w, h) = (f64::from(image.width()), f64::from(image.height()));
            let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
            let points = ["top_left", "top_right", "bottom_right", "bottom_left"].map(|id| {
                let [x, y] = p.vec2(id);
                [x * w, y * h]
            });
            // Inverse mapping: from output positions back into the image.
            let (from, to) = if p.str("mode") == "rectify" { (corners, points) } else { (points, corners) };
            let map = Homography::from_points(from, to)
                .ok_or_else(|| NodeError::failed("three of the corners lie on one line"))?;
            let interp = interp_of(p);
            let (ow, oh) = (image.width(), image.height());
            image_out(warp_image(cx, image, p, |plane, edge| algo::perspective(plane, ow, oh, &map, interp, edge))?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("geom.tile", 1, "Tile")
            .describe("Repeats the image in a grid: shrunk to fit the same size, or making a larger image.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "mode",
                "Mode",
                "fit",
                &[("fit", "Shrink copies into the same size"), ("grow", "Grow the image")],
            ))
            .param(ParamSpec::int("columns", "Columns", 2, 1, 64))
            .param(ParamSpec::int("rows", "Rows", 2, 1, 64))
            .param(
                ParamSpec::bool("mirror", "Mirror", false)
                    .describe("Mirror every other copy so copies meet without seams."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (columns, rows, mirror) = (p.u32("columns"), p.u32("rows"), p.bool("mirror"));
            let (w, h) = (image.width(), image.height());
            if p.str("mode") == "grow" {
                let (ow, oh) = (w.saturating_mul(columns), h.saturating_mul(rows));
                check_size(ow, oh)?;
                return image_out(per_plane(cx, image, false, |plane| {
                    Ok(algo::tile(plane, ow, oh, mirror))
                })?);
            }
            let cell = |side: u32, count: u32| ((f64::from(side) / f64::from(count)).round() as u32).max(1);
            let (cw, ch) = (cell(w, columns), cell(h, rows));
            image_out(resized(cx, image, |plane| {
                algo::tile(&algo::resize(plane, cw, ch), w, h, mirror)
            })?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("geom.offset", 1, "Offset")
            .describe("Moves the image, wrapping what leaves one side around to the other, or leaving it transparent.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("x", "Right", 0, -i64::from(MAX_SIDE), i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .param(ParamSpec::int("y", "Down", 0, -i64::from(MAX_SIDE), i64::from(MAX_SIDE)).unit(Unit::Pixels))
            .param(ParamSpec::bool("wrap", "Wrap around", true))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (dx, dy) = (p.i64("x"), p.i64("y"));
            if p.bool("wrap") {
                return image_out(per_plane(cx, image, false, |plane| {
                    Ok(algo::offset(plane, dx, dy, Edge::Wrap))
                })?);
            }
            let mut planes: Vec<Plane<f32>> = image.planes().to_vec();
            if image.alpha().is_none() {
                planes.push(Plane::new(image.width(), image.height(), 1.0));
            }
            let mut out = Vec::with_capacity(planes.len());
            for plane in &planes {
                cx.check()?;
                out.push(algo::offset(plane, dx, dy, Edge::Constant(0.0)));
            }
            let alpha = out.pop();
            image_out(assemble(image.transfer(), out, alpha)?)
        },
    ))?;
    Ok(())
}

fn register_resizing(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("resize.resize", 1, "Resize")
            .describe(
                "Resamples to a new size. Area averaging is best for shrinking before dithering; Lanczos is sharpest.",
            )
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "method",
                "Method",
                "area",
                &[
                    ("area", "Area average"),
                    ("nearest", "Nearest"),
                    ("bilinear", "Bilinear"),
                    ("bicubic", "Bicubic (Catmull–Rom)"),
                    ("mitchell", "Mitchell–Netravali"),
                    ("lanczos3", "Lanczos 3"),
                ],
            ))
            .param(ParamSpec::choice(
                "by",
                "Size by",
                "factor",
                &[("factor", "Factor"), ("pixels", "Pixels")],
            ))
            .param(
                ParamSpec::float("factor", "Factor", 0.5, 0.01, 16.0)
                    .log()
                    .when("by", &[json!("factor")]),
            )
            .param(
                ParamSpec::int("width", "Width", 0, 0, i64::from(MAX_SIDE))
                    .unit(Unit::Pixels)
                    .when("by", &[json!("pixels")])
                    .describe("0 keeps the aspect ratio from the height."),
            )
            .param(
                ParamSpec::int("height", "Height", 0, 0, i64::from(MAX_SIDE))
                    .unit(Unit::Pixels)
                    .when("by", &[json!("pixels")])
                    .describe("0 keeps the aspect ratio from the width."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let (iw, ih) = (f64::from(image.width()), f64::from(image.height()));
            let side = |v: f64| v.round().max(1.0).min(f64::from(u32::MAX)) as u32;
            let (w, h) = if p.str("by") == "pixels" {
                match (p.u32("width"), p.u32("height")) {
                    (0, 0) => (image.width(), image.height()),
                    (0, h) => (side(iw * f64::from(h) / ih), h),
                    (w, 0) => (w, side(ih * f64::from(w) / iw)),
                    (w, h) => (w, h),
                }
            } else {
                let f = p.f64("factor");
                (side(iw * f), side(ih * f))
            };
            check_size(w, h)?;
            let filter = match p.str("method") {
                "nearest" => Filter::Nearest,
                "bilinear" => Filter::Bilinear,
                "bicubic" => Filter::CatmullRom,
                "mitchell" => Filter::Mitchell,
                "lanczos3" => Filter::Lanczos3,
                _ => Filter::Area,
            };
            image_out(resized(cx, image, |plane| algo::resample(plane, w, h, filter))?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("resize.pixel_art", 1, "Pixel-art upscale")
            .describe("Enlarges pixel art and rounds its diagonals without adding colors: Scale2x (the same as EPX), Scale3x, or Scale2x twice.")
            .input("image", "Image", PortType::Image)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice(
                "algorithm",
                "Algorithm",
                "scale2x",
                &[("scale2x", "Scale2x / EPX (2×)"), ("scale3x", "Scale3x (3×)"), ("scale4x", "Scale4x (4×)")],
            ))
            .param(
                ParamSpec::float("tolerance", "Tolerance", 0.0, 0.0, 0.5)
                    .describe("How far apart two pixels may be and still count as the same color."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let factor = match p.str("algorithm") {
                "scale3x" => 3,
                "scale4x" => 4,
                _ => 2,
            };
            check_size(image.width().saturating_mul(factor), image.height().saturating_mul(factor))?;
            let tolerance = p.f32("tolerance");
            let refs: Vec<&Plane<f32>> = image.planes().iter().collect();
            cx.check()?;
            let planes = match factor {
                3 => algo::scale3x(&refs, tolerance),
                4 => {
                    let twice = algo::scale2x(&refs, tolerance);
                    cx.check()?;
                    algo::scale2x(&twice.iter().collect::<Vec<_>>(), tolerance)
                }
                _ => algo::scale2x(&refs, tolerance),
            };
            image_out(Image::new(image.layout(), image.transfer(), planes).map_err(NodeError::failed)?)
        },
    ))?;
    Ok(())
}
