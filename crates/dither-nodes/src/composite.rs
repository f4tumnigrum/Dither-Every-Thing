//! `composite.*` and `mask.*`: layers and blend modes, binary-safe selection between dithered
//! results, text layers, and the masks that drive them.
//!
//! Masks and text are drawn at the composition size, and every position and length is in
//! composition pixels (§6.4).

use std::sync::Arc;

use dither_algo_composite::{
    self as composite, Align, Blend, BlendMode, ChromaKey, Combine, Extend, FillRule, Gradient, MaskDither, Shape,
    Stroke, TextLayer,
};
use dither_algo_filter::resize_image;
use dither_base::{Image, Plane};
use dither_color::Rgb8;
use dither_graph::doc::AssetKind;
use dither_graph::node::{input, optional};
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError, Value,
};
use serde_json::{Value as Json, json};

use crate::common::{image, image_out, one};

/// Coordinates may reach this far outside the composition, in composition pixels.
const REACH: f64 = 100_000.0;

fn failed(e: composite::Error) -> NodeError {
    match e {
        composite::Error::Cancelled(_) => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

fn mask_input<'v>(inputs: &'v [Option<Value>], i: usize, name: &str) -> Result<&'v Arc<Plane<f32>>, NodeError> {
    input(inputs, i, name, Value::as_mask)
}

fn indexed_input<'v>(
    inputs: &'v [Option<Value>],
    i: usize,
    name: &str,
) -> Result<(&'v Arc<dither_color::Indexed>, u32), NodeError> {
    input(inputs, i, name, |v| match v {
        Value::Indexed { image, scale } => Some((image, *scale)),
        _ => None,
    })
}

fn invert_param() -> ParamSpec {
    ParamSpec::bool("invert", "Invert", false)
}

/// A mask result, inverted when the `invert` parameter says so.
fn mask_out(mask: Plane<f32>, p: &Params) -> Result<Vec<Value>, NodeError> {
    let mask = if p.bool("invert") {
        composite::invert(&mask)
    } else {
        mask
    };
    one(Value::Mask(Arc::new(mask)))
}

fn point(p: &Params, id: &str) -> [f32; 2] {
    p.vec2(id).map(|v| v as f32)
}

fn feather_param() -> ParamSpec {
    ParamSpec::float("feather", "Feather", 0.0, 0.0, 1000.0)
        .unit(Unit::Pixels)
        .describe("Softens the edge over about this many pixels each way.")
}

/// The planes of `image` resized to `width × height` when they differ.
fn fit_image(image: &Arc<Image>, width: u32, height: u32) -> Arc<Image> {
    if (image.width(), image.height()) == (width, height) {
        return image.clone();
    }
    Arc::new(resize_image(image, width, height))
}

/// The mask at `width × height`, area-averaged when it differs.
fn fit_mask(mask: &Plane<f32>, width: u32, height: u32) -> Plane<f32> {
    composite::resample(mask, width, height)
}

fn shape(p: &Params) -> Result<Shape, NodeError> {
    let rule = match p.str("rule") {
        "evenodd" => FillRule::EvenOdd,
        _ => FillRule::NonZero,
    };
    let angle = p.f32("angle").to_radians();
    let size = point(p, "size");
    Ok(match p.str("shape") {
        "ellipse" => Shape::Ellipse {
            center: point(p, "center"),
            radii: [size[0] / 2.0, size[1] / 2.0],
            angle,
        },
        "polygon" => Shape::Polygon {
            contours: vec![composite::parse_points(p.str("points")).map_err(NodeError::failed)?],
            rule,
        },
        "path" => Shape::Polygon {
            contours: composite::parse_path(p.str("path"), composite::TOLERANCE).map_err(NodeError::failed)?,
            rule,
        },
        _ => Shape::Rect {
            center: point(p, "center"),
            size,
            angle,
            radius: p.f32("radius"),
        },
    })
}

/// Brush strokes from JSON: `[{"points": [[x, y], [x, y, pressure], …], "width": 8,
/// "hardness": 0.8, "opacity": 1, "erase": false}, …]`, in composition pixels. Only `points` is
/// required.
pub fn parse_strokes(text: &str) -> Result<Vec<Stroke>, String> {
    let json: Json = serde_json::from_str(text).map_err(|e| format!("strokes: {e}"))?;
    let items = json.as_array().ok_or("strokes: expected a list of strokes")?;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let number = |key: &str, default: f32| item.get(key).and_then(Json::as_f64).map_or(default, |v| v as f32);
            let points = item
                .get("points")
                .and_then(Json::as_array)
                .ok_or_else(|| format!("stroke {i}: expected \"points\": [[x, y], …]"))?
                .iter()
                .map(|pt| {
                    let v: Vec<f32> = pt
                        .as_array()
                        .map(|a| a.iter().filter_map(Json::as_f64).map(|v| v as f32).collect())
                        .unwrap_or_default();
                    match v.as_slice() {
                        [x, y] => Ok([*x, *y, 1.0]),
                        [x, y, pressure] => Ok([*x, *y, *pressure]),
                        _ => Err(format!("stroke {i}: a point is [x, y] or [x, y, pressure]")),
                    }
                })
                .collect::<Result<Vec<_>, String>>()?;
            let defaults = Stroke::default();
            Ok(Stroke {
                points,
                width: number("width", defaults.width),
                hardness: number("hardness", defaults.hardness),
                opacity: number("opacity", defaults.opacity),
                erase: item.get("erase").and_then(Json::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

fn register_composite(r: &mut Registry) -> Result<(), RegistryError> {
    let modes: Vec<(&str, &str)> = BlendMode::ALL.iter().map(|m| (m.name(), m.label())).collect();
    r.register(FnNode::new(
        NodeMeta::new("composite.blend", 1, "Blend")
            .describe(
                "Puts a layer over a base with a blend mode, in linear light. A mask limits where the layer \
                 shows. Blend continuous-tone images before dithering; to combine dithered results use \
                 composite.select, which never mixes their colors.",
            )
            .input("base", "Base", PortType::Image)
            .input("layer", "Layer", PortType::Image)
            .optional_input("mask", "Mask", PortType::Mask)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::choice("mode", "Mode", "normal", &modes))
            .param(ParamSpec::float("opacity", "Opacity", 1.0, 0.0, 1.0))
            .param(
                ParamSpec::bool("clip", "Clip to base", false)
                    .describe("Show the layer only where the base is opaque, as a clipping mask does."),
            ),
        |cx, inputs, p| {
            let base = image(inputs, 0, "base")?;
            let (w, h) = (base.width(), base.height());
            let layer = fit_image(image(inputs, 1, "layer")?, w, h);
            let mask = optional(inputs, 2, Value::as_mask).map(|m| fit_mask(m, w, h));
            let blend = Blend {
                mode: BlendMode::from_name(p.str("mode")).unwrap_or_default(),
                opacity: p.f32("opacity"),
                clip: p.bool("clip"),
            };
            image_out(composite::blend(base, &layer, mask.as_ref(), blend, cx.cancel).map_err(failed)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("composite.select", 1, "Select between results")
            .describe(
                "Takes each pixel from one dithered result or the other, by a mask dithered to one bit, on \
                 a palette merged from both. Dithered results must not be blended: that makes grays \
                 neither has (§9.6).",
            )
            .input("a", "Where the mask is off", PortType::Indexed)
            .input("b", "Where the mask is on", PortType::Indexed)
            .input("mask", "Mask", PortType::Mask)
            .output("indexed", "Result", PortType::Indexed)
            .param(ParamSpec::choice(
                "method",
                "Mask to one bit",
                "bayer-4",
                &[
                    ("threshold", "Threshold"),
                    ("bayer-2", "Bayer 2×2"),
                    ("bayer-4", "Bayer 4×4"),
                    ("bayer-8", "Bayer 8×8"),
                ],
            ))
            .param(ParamSpec::float("level", "Threshold", 0.5, 0.0, 1.0).when("method", &[json!("threshold")]))
            .caps(Capabilities::POINTWISE),
        |cx, inputs, p| {
            let (a, scale) = indexed_input(inputs, 0, "a")?;
            let (b, _) = indexed_input(inputs, 1, "b")?;
            let mask = mask_input(inputs, 2, "mask")?;
            if (a.width(), a.height()) != (b.width(), b.height()) {
                return Err(NodeError::failed(format!(
                    "the results are {}×{} and {}×{}; dither both at the same pixel size",
                    a.width(),
                    a.height(),
                    b.width(),
                    b.height()
                )));
            }
            cx.check()?;
            let mask = fit_mask(mask, a.width(), a.height());
            let how = match p.str("method") {
                "threshold" => MaskDither::Threshold((f64::from(p.f32("level")) * 65535.0).round() as u16),
                "bayer-2" => MaskDither::Bayer(1),
                "bayer-8" => MaskDither::Bayer(3),
                _ => MaskDither::Bayer(2),
            };
            let bits = composite::dither_mask(&mask, how, [0, 0]);
            let selected = composite::select(a, b, &bits).map_err(failed)?;
            one(Value::Indexed {
                image: Arc::new(selected),
                scale,
            })
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("composite.text", 1, "Text")
            .describe(
                "A text layer, shaped and laid out with cosmic-text (CJK, bidirectional and complex scripts) \
                 in the chosen font, drawn over transparency at the composition size. Put it on an image with \
                 composite.blend before dithering.",
            )
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::string("text", "Text", "Text", true))
            .param(ParamSpec::asset("font", "Font", &[AssetKind::Font]))
            .param(
                ParamSpec::asset("fallback", "Fallback font", &[AssetKind::Font])
                    .describe("Draws the characters the font lacks."),
            )
            .param(ParamSpec::float("size", "Size", 48.0, 1.0, 4096.0).unit(Unit::Pixels))
            .param(ParamSpec::float("line_height", "Line height", 1.2, 0.5, 4.0))
            .param(ParamSpec::float("letter_spacing", "Letter spacing", 0.0, -0.5, 2.0).describe("In ems."))
            .param(
                ParamSpec::vec2("position", "Position", [0.0, 0.0], -REACH, REACH)
                    .unit(Unit::Pixels)
                    .describe("The top left corner of the text box."),
            )
            .param(
                ParamSpec::float("wrap", "Wrap width", 0.0, 0.0, REACH)
                    .unit(Unit::Pixels)
                    .describe("Lines wrap at this width; 0 breaks only at new lines."),
            )
            .param(ParamSpec::choice(
                "align",
                "Align",
                "left",
                &[
                    ("left", "Left"),
                    ("center", "Center"),
                    ("right", "Right"),
                    ("justified", "Justified"),
                ],
            ))
            .param(ParamSpec::float("angle", "Angle", 0.0, -360.0, 360.0).unit(Unit::Degrees))
            .param(ParamSpec::color("color", "Color", Rgb8::WHITE))
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let id = p.asset("font").ok_or_else(|| NodeError::failed("no font chosen"))?;
            let font = cx.assets.bytes(id).map_err(NodeError::Failed)?;
            let fallback = match p.asset("fallback") {
                Some(id) => Some(cx.assets.bytes(id).map_err(NodeError::Failed)?),
                None => None,
            };
            let mut fonts: Vec<&[u8]> = vec![&font];
            fonts.extend(fallback.as_deref());
            let wrap = p.f32("wrap");
            let layer = TextLayer {
                text: p.str("text"),
                fonts: &fonts,
                size: p.f32("size"),
                line_height: p.f32("line_height"),
                letter_spacing: p.f32("letter_spacing"),
                origin: point(p, "position"),
                wrap_width: (wrap > 0.0).then_some(wrap),
                align: match p.str("align") {
                    "center" => Align::Center,
                    "right" => Align::Right,
                    "justified" => Align::Justified,
                    _ => Align::Left,
                },
                angle: p.f32("angle").to_radians(),
                color: p.color("color").linear(),
            };
            let (w, h) = cx.comp_size;
            image_out(composite::render_text(&layer, w, h, cx.cancel).map_err(failed)?)
        },
    ))?;
    Ok(())
}

fn register_masks(r: &mut Registry) -> Result<(), RegistryError> {
    let rect = json!("rect");
    let closed = [json!("polygon"), json!("path")];
    r.register(FnNode::new(
        NodeMeta::new("mask.shape", 1, "Shape mask")
            .describe(
                "A rectangle, ellipse, polygon or Bézier path, antialiased by exact coverage and optionally \
                 feathered. Polygons and paths are in absolute composition pixels.",
            )
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::choice(
                "shape",
                "Shape",
                "rect",
                &[
                    ("rect", "Rectangle"),
                    ("ellipse", "Ellipse"),
                    ("polygon", "Polygon"),
                    ("path", "Path"),
                ],
            ))
            .param(
                ParamSpec::vec2("center", "Center", [32.0, 32.0], -REACH, REACH)
                    .unit(Unit::Pixels)
                    .when("shape", &[rect.clone(), json!("ellipse")]),
            )
            .param(
                ParamSpec::vec2("size", "Size", [32.0, 32.0], 0.0, REACH)
                    .unit(Unit::Pixels)
                    .when("shape", &[rect.clone(), json!("ellipse")]),
            )
            .param(
                ParamSpec::float("angle", "Angle", 0.0, -360.0, 360.0)
                    .unit(Unit::Degrees)
                    .when("shape", &[rect.clone(), json!("ellipse")]),
            )
            .param(
                ParamSpec::float("radius", "Corner radius", 0.0, 0.0, REACH)
                    .unit(Unit::Pixels)
                    .when("shape", &[rect]),
            )
            .param(
                ParamSpec::string("points", "Points", "8,8 56,8 32,56", false)
                    .describe("x,y pairs separated by spaces.")
                    .when("shape", &[json!("polygon")]),
            )
            .param(
                ParamSpec::string("path", "Path", "M8 32 C8 0 56 0 56 32 C56 64 8 64 8 32 Z", true)
                    .describe("SVG path data: M, L, H, V, C, S, Q, T and Z, absolute or relative.")
                    .when("shape", &[json!("path")]),
            )
            .param(
                ParamSpec::choice(
                    "rule",
                    "Fill rule",
                    "nonzero",
                    &[("nonzero", "Nonzero"), ("evenodd", "Even-odd")],
                )
                .when("shape", &closed),
            )
            .param(feather_param())
            .param(invert_param())
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let (w, h) = cx.comp_size;
            let mask = composite::shape_mask(&shape(p)?, w, h, p.f32("feather"), cx.cancel).map_err(failed)?;
            mask_out(mask, p)
        },
    ))?;

    let linear = [json!("linear")];
    let radial = [json!("radial")];
    r.register(FnNode::new(
        NodeMeta::new("mask.gradient", 1, "Gradient mask")
            .describe("A linear or radial ramp from 0 to 1.")
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::names("kind", "Kind", "linear", &["linear", "radial"]))
            .param(
                ParamSpec::vec2("from", "From", [0.0, 0.0], -REACH, REACH)
                    .unit(Unit::Pixels)
                    .when("kind", &linear),
            )
            .param(
                ParamSpec::vec2("to", "To", [64.0, 0.0], -REACH, REACH)
                    .unit(Unit::Pixels)
                    .when("kind", &linear),
            )
            .param(
                ParamSpec::vec2("center", "Center", [32.0, 32.0], -REACH, REACH)
                    .unit(Unit::Pixels)
                    .when("kind", &radial),
            )
            .param(
                ParamSpec::vec2("radius", "Radius", [32.0, 32.0], 0.0, REACH)
                    .unit(Unit::Pixels)
                    .when("kind", &radial),
            )
            .param(
                ParamSpec::float("angle", "Angle", 0.0, -360.0, 360.0)
                    .unit(Unit::Degrees)
                    .when("kind", &radial),
            )
            .param(ParamSpec::choice(
                "extend",
                "Past the ends",
                "pad",
                &[("pad", "Hold"), ("repeat", "Repeat"), ("reflect", "Reflect")],
            ))
            .param(ParamSpec::bool("smooth", "Ease", false).describe("A smoothstep instead of a straight ramp."))
            .param(invert_param()),
        |cx, _, p| {
            let shape = if p.str("kind") == "radial" {
                Gradient::Radial {
                    center: point(p, "center"),
                    radius: point(p, "radius"),
                    angle: p.f32("angle").to_radians(),
                }
            } else {
                Gradient::Linear {
                    from: point(p, "from"),
                    to: point(p, "to"),
                }
            };
            let extend = match p.str("extend") {
                "repeat" => Extend::Repeat,
                "reflect" => Extend::Reflect,
                _ => Extend::Pad,
            };
            let (w, h) = cx.comp_size;
            let mask = composite::gradient(&shape, extend, p.bool("smooth"), w, h, cx.cancel).map_err(failed)?;
            mask_out(mask, p)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.luma_key", 1, "Luminance key")
            .describe("Keeps the pixels whose tone (sRGB-encoded luminance) lies in a range.")
            .input("image", "Image", PortType::Image)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::float("low", "From", 0.5, 0.0, 1.0))
            .param(ParamSpec::float("high", "To", 1.0, 0.0, 1.0))
            .param(ParamSpec::float("softness", "Softness", 0.1, 0.0, 1.0))
            .param(invert_param()),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let mask = composite::luma_key(image, p.f32("low"), p.f32("high"), p.f32("softness"), cx.cancel)
                .map_err(failed)?;
            mask_out(mask, p)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.chroma_key", 1, "Chroma key")
            .describe(
                "A matte that is 0 on the key color and 1 elsewhere, by distance in OKLab. Lowering the \
                 lightness weight keys the color's shadows and highlights too.",
            )
            .input("image", "Image", PortType::Image)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::color("color", "Key color", Rgb8::new(0, 255, 0)))
            .param(ParamSpec::float("tolerance", "Tolerance", 0.1, 0.0, 1.0))
            .param(ParamSpec::float("softness", "Softness", 0.08, 0.0, 1.0))
            .param(ParamSpec::float("lightness", "Lightness weight", 0.2, 0.0, 1.0))
            .param(invert_param()),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let key = ChromaKey {
                color: p.color("color").linear(),
                tolerance: p.f32("tolerance"),
                softness: p.f32("softness"),
                lightness_weight: p.f32("lightness"),
            };
            mask_out(composite::chroma_key(image, &key, cx.cancel).map_err(failed)?, p)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.brush", 1, "Brush mask")
            .describe(
                "Hand-painted strokes kept as vectors, so they render the same at any resolution. Strokes \
                 are JSON, [{\"points\": [[x, y, pressure?], …], \"width\": 8, \"hardness\": 0.8, \
                 \"opacity\": 1, \"erase\": false}, …] in composition pixels: in the strokes parameter, or, \
                 for long paintings, in a blob asset holding the same JSON as UTF-8, which takes precedence.",
            )
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::string("strokes", "Strokes", "[]", true).hint(dither_graph::param::Hint::Code))
            .param(ParamSpec::asset("asset", "Strokes file", &[AssetKind::Blob]))
            .param(invert_param())
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let strokes = match p.asset("asset") {
                Some(id) => {
                    let bytes = cx.assets.bytes(id).map_err(NodeError::Failed)?;
                    let text = std::str::from_utf8(&bytes).map_err(|_| NodeError::failed("strokes: not UTF-8"))?;
                    parse_strokes(text)
                }
                None => parse_strokes(p.str("strokes")),
            }
            .map_err(NodeError::Failed)?;
            let (w, h) = cx.comp_size;
            mask_out(composite::stroke_mask(&strokes, w, h, cx.cancel).map_err(failed)?, p)
        },
    ))?;

    let ops: Vec<(&str, &str)> = Combine::ALL
        .iter()
        .map(|c| {
            let label = match c {
                Combine::Add => "Add (union)",
                Combine::Subtract => "Subtract",
                Combine::Intersect => "Intersect",
                Combine::Difference => "Difference",
                Combine::Max => "Lighter",
                Combine::Min => "Darker",
            };
            (c.name(), label)
        })
        .collect();
    r.register(FnNode::new(
        NodeMeta::new("mask.combine", 1, "Combine masks")
            .describe("Union, difference or intersection of two masks; b is resized to a when they differ.")
            .input("a", "A", PortType::Mask)
            .input("b", "B", PortType::Mask)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::choice("op", "Operation", "add", &ops)),
        |_, inputs, p| {
            let a = mask_input(inputs, 0, "a")?;
            let b = fit_mask(mask_input(inputs, 1, "b")?, a.width(), a.height());
            let how = Combine::from_name(p.str("op")).unwrap_or_default();
            one(Value::Mask(Arc::new(composite::combine(a, &b, how).map_err(failed)?)))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.feather", 1, "Feather mask")
            .describe("Grows or shrinks a mask, then softens its edge.")
            .input("mask", "Mask", PortType::Mask)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::float("radius", "Feather", 4.0, 0.0, 512.0).unit(Unit::Pixels))
            .param(
                ParamSpec::float("grow", "Grow", 0.0, -256.0, 256.0)
                    .unit(Unit::Pixels)
                    .describe("Moves the edge out (positive) or in (negative)."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let mask = mask_input(inputs, 0, "mask")?;
            let out = composite::feather(mask, p.f32("radius"), p.f32("grow"), cx.cancel).map_err(failed)?;
            one(Value::Mask(Arc::new(out)))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.invert", 1, "Invert mask")
            .input("mask", "Mask", PortType::Mask)
            .output("mask", "Mask", PortType::Mask),
        |_, inputs, _| {
            let mask = mask_input(inputs, 0, "mask")?;
            one(Value::Mask(Arc::new(composite::invert(mask))))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("mask.threshold", 1, "Threshold mask")
            .describe("1 where the mask reaches the level, 0 below, with an optional soft edge.")
            .input("mask", "Mask", PortType::Mask)
            .output("mask", "Mask", PortType::Mask)
            .param(ParamSpec::float("level", "Level", 0.5, 0.0, 1.0))
            .param(ParamSpec::float("softness", "Softness", 0.0, 0.0, 0.5)),
        |_, inputs, p| {
            let mask = mask_input(inputs, 0, "mask")?;
            let out = composite::threshold(mask, p.f32("level"), p.f32("softness"));
            one(Value::Mask(Arc::new(out)))
        },
    ))?;
    Ok(())
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_composite(r)?;
    register_masks(r)
}
