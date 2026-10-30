//! `tone.*`: tone and colour adjustments, 3D LUTs and histogram-based contrast, one node per
//! operation. Each takes an optional mask that limits the effect: the result where the mask is 1,
//! the input where it is 0, mixed in linear light between.
//!
//! The work happens in `dither_algo_tone`, which documents the space each adjustment works in
//! (levels and curves on sRGB-encoded values, exposure and white balance in linear light, …) and
//! why statistics come from a proxy with a long side of 512 pixels.

use dither_algo_tone::{
    AutoLevels, BrightnessContrast, ChannelMixer, Channels, Clahe, Cube, CubeOptions, Curve, Curves, Encoding,
    Equalize, EqualizeMode, Exposure, Gamma, GradientMap, GradientSpace, GrayMethod, Grayscale, HueRange,
    HueSaturation, Invert, Levels, LutInterpolation, Posterize, Vibrance, WhiteBalance, mix,
};
use dither_base::Image;
use dither_color::Rgb8;
use dither_graph::doc::AssetKind;
use dither_graph::node::optional;
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, EvalCx, EvalFn, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError,
    Value,
};
use serde_json::json;

use crate::common::{image, image_out, one};

/// An adjustment's body: the changed image, or `None` when the settings change nothing.
type Adjustment = fn(&EvalCx<'_>, &Image, &Params) -> Result<Option<Image>, NodeError>;

/// A node with input `image`, optional input `mask` and output `image` around `adjust`. Settings
/// that change nothing pass the input through as it is.
fn node(meta: NodeMeta, adjust: Adjustment) -> FnNode<impl EvalFn> {
    let meta = meta
        .input("image", "Image", PortType::Image)
        .optional_input("mask", "Mask", PortType::Mask)
        .output("image", "Image", PortType::Image);
    FnNode::new(meta, move |cx, inputs, p| {
        let source = image(inputs, 0, "image")?;
        cx.check()?;
        let Some(result) = adjust(cx, source, p)? else {
            return one(Value::Image(source.clone()));
        };
        let result = match optional(inputs, 1, Value::as_mask) {
            Some(mask) => mix(source, &result, mask, cx.cancel)?,
            None => result,
        };
        image_out(result)
    })
}

/// `space`: the values an adjustment is defined on.
fn encoding_param() -> ParamSpec {
    ParamSpec::choice(
        "space",
        "Work on",
        "srgb",
        &[("srgb", "sRGB values (as editors)"), ("linear", "Linear light")],
    )
    .describe("sRGB values behave as in photo editors; linear light treats values as amounts of light.")
}

fn encoding(p: &Params) -> Encoding {
    Encoding::from_name(p.str("space")).unwrap_or_default()
}

/// A signed amount shown in percent, stored as `-limit..=limit`.
fn percent(id: &str, label: &str, limit: f64) -> ParamSpec {
    ParamSpec::float(id, label, 0.0, -limit, limit).unit(Unit::Percent)
}

/// `amount`: how much of the effect to keep, in percent.
fn amount_param() -> ParamSpec {
    ParamSpec::float("amount", "Amount", 100.0, 0.0, 100.0)
        .unit(Unit::Percent)
        .describe("How much of the change to keep.")
}

fn fraction(p: &Params, id: &str) -> f32 {
    p.f32(id) / 100.0
}

fn mode_param() -> ParamSpec {
    ParamSpec::choice(
        "mode",
        "Change",
        "luminance",
        &[("luminance", "Luminance (keep colours)"), ("channels", "Each channel")],
    )
    .describe("Luminance adds contrast without shifting colour; each channel also balances casts.")
}

fn mode(p: &Params) -> EqualizeMode {
    EqualizeMode::from_name(p.str("mode")).unwrap_or_default()
}

fn curve(p: &Params, id: &str) -> Curve {
    let points: Vec<[f32; 2]> = p.curve(id).iter().map(|[x, y]| [*x as f32, *y as f32]).collect();
    Curve::new(&points)
}

const HUE_RANGES: [(&str, &str, Option<HueRange>); 7] = [
    ("all", "All colours", None),
    ("reds", "Reds", Some(HueRange::REDS)),
    ("yellows", "Yellows", Some(HueRange::YELLOWS)),
    ("greens", "Greens", Some(HueRange::GREENS)),
    ("cyans", "Cyans", Some(HueRange::CYANS)),
    ("blues", "Blues", Some(HueRange::BLUES)),
    ("magentas", "Magentas", Some(HueRange::MAGENTAS)),
];

fn hue_range(p: &Params) -> Option<HueRange> {
    if p.str("range") == "custom" {
        return Some(HueRange {
            center: p.f32("range_center"),
            width: p.f32("range_width") / 2.0,
            feather: p.f32("range_feather"),
        });
    }
    HUE_RANGES
        .iter()
        .find(|(id, ..)| *id == p.str("range"))
        .and_then(|(.., r)| *r)
}

const MIXER_ROWS: [(&str, &str); 3] = [
    ("red", "Red output"),
    ("green", "Green output"),
    ("blue", "Blue output"),
];

fn mixer_params() -> Vec<ParamSpec> {
    let mut specs = Vec::new();
    for (row, (out, group)) in MIXER_ROWS.iter().enumerate() {
        for (col, (source, label)) in [("red", "Red"), ("green", "Green"), ("blue", "Blue")]
            .iter()
            .enumerate()
        {
            let default = if row == col { 100.0 } else { 0.0 };
            specs.push(
                ParamSpec::float(&format!("{out}_from_{source}"), label, default, -200.0, 200.0)
                    .unit(Unit::Percent)
                    .group(group),
            );
        }
        specs.push(percent(&format!("{out}_constant"), "Constant", 100.0).group(group));
    }
    specs
}

fn mixer_rows(p: &Params) -> [[f32; 4]; 3] {
    MIXER_ROWS.map(|(out, _)| {
        let at = |s: &str| fraction(p, &format!("{out}_{s}"));
        [at("from_red"), at("from_green"), at("from_blue"), at("constant")]
    })
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(node(
        NodeMeta::new("tone.exposure", 1, "Exposure")
            .describe("Exposure in stops of linear light, as if the camera had let in more or less of it.")
            .param(
                ParamSpec::float("exposure", "Exposure", 0.0, -10.0, 10.0)
                    .unit(Unit::Stops)
                    .describe("Each stop doubles or halves the light."),
            )
            .param(
                ParamSpec::float("offset", "Offset", 0.0, -0.5, 0.5)
                    .step(0.001)
                    .describe("Added in linear light after the gain; moves the shadows most."),
            )
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let e = Exposure {
                stops: p.f32("exposure"),
                offset: p.f32("offset"),
            };
            Ok(if e.is_identity() {
                None
            } else {
                Some(e.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.brightness_contrast", 1, "Brightness / contrast")
            .describe("Brightness and contrast on sRGB values, around mid-gray, as GIMP does them.")
            .param(percent("brightness", "Brightness", 100.0))
            .param(percent("contrast", "Contrast", 100.0).describe("-100 % flattens to gray; 100 % is a threshold."))
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let bc = BrightnessContrast {
                brightness: fraction(p, "brightness"),
                contrast: fraction(p, "contrast"),
            };
            Ok(if bc.is_identity() {
                None
            } else {
                Some(bc.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.gamma", 1, "Gamma")
            .describe("A power curve: above 1 lifts the midtones, below 1 darkens them.")
            .param(ParamSpec::float("gamma", "Gamma", 1.0, 0.1, 10.0).log())
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let g = Gamma {
                gamma: p.f32("gamma"),
                encoding: encoding(p),
            };
            Ok(if g.is_identity() {
                None
            } else {
                Some(g.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.levels", 1, "Levels")
            .describe("Stretches input black and white points to output ones, with a midtone gamma between.")
            .param(
                ParamSpec::choice(
                    "channel",
                    "Channel",
                    "rgb",
                    &[("rgb", "RGB"), ("red", "Red"), ("green", "Green"), ("blue", "Blue")],
                )
                .describe("Changing one channel turns a gray image into colour."),
            )
            .param(ParamSpec::float("in_black", "Black", 0.0, 0.0, 1.0).group("Input"))
            .param(
                ParamSpec::float("gamma", "Midtones", 1.0, 0.1, 10.0)
                    .log()
                    .group("Input"),
            )
            .param(ParamSpec::float("in_white", "White", 1.0, 0.0, 1.0).group("Input"))
            .param(ParamSpec::float("out_black", "Black", 0.0, 0.0, 1.0).group("Output"))
            .param(ParamSpec::float("out_white", "White", 1.0, 0.0, 1.0).group("Output"))
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let levels = Levels {
                in_black: p.f32("in_black"),
                in_white: p.f32("in_white"),
                gamma: p.f32("gamma"),
                out_black: p.f32("out_black"),
                out_white: p.f32("out_white"),
            };
            if levels.is_identity() {
                return Ok(None);
            }
            let channels = Channels::from_name(p.str("channel")).unwrap_or_default();
            Ok(Some(levels.apply(image, channels, encoding(p), cx.cancel)?))
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.curves", 1, "Curves")
            .describe(
                "Monotone curves through control points: one for all channels, one per channel and one for \
                 luminance, which changes contrast without changing colour.",
            )
            .param(ParamSpec::curve("master", "RGB"))
            .param(ParamSpec::curve("red", "Red").group("Channels"))
            .param(ParamSpec::curve("green", "Green").group("Channels"))
            .param(ParamSpec::curve("blue", "Blue").group("Channels"))
            .param(ParamSpec::curve("luminance", "Luminance"))
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let curves = Curves {
                master: curve(p, "master"),
                red: curve(p, "red"),
                green: curve(p, "green"),
                blue: curve(p, "blue"),
                luminance: curve(p, "luminance"),
                encoding: encoding(p),
            };
            Ok(if curves.is_identity() {
                None
            } else {
                Some(curves.apply(image, cx.cancel)?)
            })
        },
    ))?;

    let mut ranges: Vec<(&str, &str)> = HUE_RANGES.iter().map(|(id, label, _)| (*id, *label)).collect();
    ranges.push(("custom", "Custom"));
    let custom = [json!("custom")];
    r.register(node(
        NodeMeta::new("tone.hsl", 1, "Hue / saturation")
            .describe("Hue, saturation and lightness in HSL of sRGB values, for all colours or one range of hues.")
            .param(ParamSpec::float("hue", "Hue", 0.0, -180.0, 180.0).unit(Unit::Degrees))
            .param(percent("saturation", "Saturation", 100.0))
            .param(percent("lightness", "Lightness", 100.0))
            .param(
                ParamSpec::choice("range", "Colours", "all", &ranges)
                    .group("Range")
                    .describe("Limit the change to one range of hues; grays are left alone."),
            )
            .param(
                ParamSpec::float("range_center", "Center", 0.0, 0.0, 360.0)
                    .unit(Unit::Degrees)
                    .group("Range")
                    .when("range", &custom),
            )
            .param(
                ParamSpec::float("range_width", "Width", 30.0, 0.0, 360.0)
                    .unit(Unit::Degrees)
                    .group("Range")
                    .when("range", &custom),
            )
            .param(
                ParamSpec::float("range_feather", "Feather", 30.0, 0.0, 180.0)
                    .unit(Unit::Degrees)
                    .group("Range")
                    .when("range", &custom),
            )
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let hsl = HueSaturation {
                hue: p.f32("hue"),
                saturation: fraction(p, "saturation"),
                lightness: fraction(p, "lightness"),
                range: hue_range(p),
            };
            Ok(if hsl.is_identity() {
                None
            } else {
                Some(hsl.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.vibrance", 1, "Vibrance")
            .describe("Chroma in OKLCh: vibrance favours dull colours, saturation changes all alike; hue stays.")
            .param(percent("vibrance", "Vibrance", 100.0))
            .param(percent("saturation", "Saturation", 100.0))
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let v = Vibrance {
                vibrance: fraction(p, "vibrance"),
                saturation: fraction(p, "saturation"),
            };
            Ok(if v.is_identity_for(image) {
                None
            } else {
                Some(v.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.white_balance", 1, "White balance")
            .describe(
                "Corrects for light of a colour temperature and tint, by Bradford adaptation to D65 in linear \
                 light. Lower temperatures cool the picture, higher warm it.",
            )
            .param(
                ParamSpec::float("temperature", "Temperature", 6500.0, 2000.0, 15000.0)
                    .log()
                    .step(10.0)
                    .describe("The colour of the light the picture was taken in, in kelvin; 6500 changes nothing."),
            )
            .param(percent("tint", "Tint", 100.0).describe("Positive adds magenta, negative green."))
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let wb = WhiteBalance {
                temperature: p.f32("temperature"),
                tint: fraction(p, "tint"),
            };
            Ok(if wb.is_identity() {
                None
            } else {
                Some(wb.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.channel_mixer", 1, "Channel mixer")
            .describe("Each output channel as a weighted sum of the input channels plus a constant.")
            .params(mixer_params())
            .param(ParamSpec::bool("monochrome", "Monochrome", false).describe("One gray output from the red row."))
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let mixer = ChannelMixer {
                rows: mixer_rows(p),
                monochrome: p.bool("monochrome"),
                encoding: encoding(p),
            };
            Ok(if mixer.is_identity() {
                None
            } else {
                Some(mixer.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.invert", 1, "Invert")
            .describe("A negative: 1 − value, on sRGB values as editors invert.")
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| Ok(Some(Invert { encoding: encoding(p) }.apply(image, cx.cancel)?)),
    ))?;

    r.register(node(
        NodeMeta::new("tone.posterize", 1, "Posterize")
            .describe("Rounds each channel to a number of evenly spaced levels.")
            .param(ParamSpec::int("levels", "Levels", 4, 2, 256).describe("Levels per channel."))
            .param(encoding_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let posterize = Posterize {
                levels: p.u32("levels"),
                encoding: encoding(p),
            };
            Ok(Some(posterize.apply(image, cx.cancel)?))
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.grayscale", 1, "Grayscale")
            .describe("Removes colour, all the way or in part, by one of several definitions of gray.")
            .param(
                ParamSpec::choice(
                    "method",
                    "Method",
                    "luminance",
                    &[
                        ("luminance", "Luminance (same light)"),
                        ("lightness", "Lightness (OKLab, as seen)"),
                        ("luma", "Luma (Rec. 601 on sRGB)"),
                        ("average", "Average"),
                        ("midrange", "HSL lightness"),
                        ("value", "HSV value (brightest)"),
                        ("red", "Red channel"),
                        ("green", "Green channel"),
                        ("blue", "Blue channel"),
                    ],
                )
                .describe("Luminance keeps the light; lightness keeps how light colours look."),
            )
            .param(amount_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let gray = Grayscale {
                method: GrayMethod::from_name(p.str("method")).unwrap_or_default(),
                amount: fraction(p, "amount"),
            };
            Ok(if gray.is_identity_for(image) {
                None
            } else {
                Some(gray.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.gradient_map", 1, "Gradient map")
            .describe("Colours each pixel by its tone along a gradient: duotones, false colour, tinted grays.")
            .param(ParamSpec::gradient(
                "gradient",
                "Gradient",
                &[(0.0, Rgb8::BLACK), (1.0, Rgb8::WHITE)],
            ))
            .param(
                ParamSpec::choice(
                    "interpolate",
                    "Blend stops in",
                    "srgb",
                    &[
                        ("srgb", "sRGB"),
                        ("linear", "Linear light"),
                        ("oklab", "OKLab (perceptual)"),
                    ],
                )
                .describe("OKLab gives even steps between very different colours."),
            )
            .param(ParamSpec::bool("reverse", "Reverse", false))
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let stops: Vec<(f32, [f32; 3])> = p
                .gradient("gradient")
                .iter()
                .map(|(at, c)| (*at as f32, c.linear()))
                .collect();
            let space = GradientSpace::from_name(p.str("interpolate")).unwrap_or_default();
            let map = GradientMap::new(&stops, space, p.bool("reverse"));
            Ok(Some(map.apply(image, cx.cancel)?))
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.lut", 1, "3D LUT")
            .describe(
                "Runs the picture through a .cube 3D LUT, such as a film look or a grade. No LUT passes it through.",
            )
            .param(ParamSpec::asset("lut", "LUT", &[AssetKind::Lut]).describe("A .cube file."))
            .param(
                ParamSpec::choice(
                    "interpolation",
                    "Interpolation",
                    "tetrahedral",
                    &[("tetrahedral", "Tetrahedral"), ("trilinear", "Trilinear")],
                )
                .describe("Tetrahedral is smoother along the grays, as grading tools use."),
            )
            .param(
                ParamSpec::choice(
                    "input",
                    "LUT expects",
                    "srgb",
                    &[("srgb", "sRGB values"), ("linear", "Linear light")],
                )
                .describe("Most creative LUTs expect sRGB values."),
            )
            .param(amount_param())
            .caps(Capabilities::POINTWISE),
        |cx, image, p| {
            let Some(id) = p.asset("lut") else {
                return Ok(None);
            };
            let bytes = cx.assets.bytes(id).map_err(NodeError::Failed)?;
            let cube = Cube::parse(&bytes).map_err(|e| NodeError::failed(format!("LUT: {e}")))?;
            let options = CubeOptions {
                interpolation: LutInterpolation::from_name(p.str("interpolation")).unwrap_or_default(),
                encoding: Encoding::from_name(p.str("input")).unwrap_or_default(),
                amount: fraction(p, "amount"),
            };
            Ok(Some(cube.apply(image, options, cx.cancel)?))
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.auto_levels", 1, "Auto levels")
            .describe(
                "Stretches the tones so a small share of pixels clip at black and at white, measured on a \
                 512-pixel proxy so preview and export agree.",
            )
            .param(
                ParamSpec::float("clip_black", "Clip shadows", 0.5, 0.0, 10.0)
                    .unit(Unit::Percent)
                    .step(0.01),
            )
            .param(
                ParamSpec::float("clip_white", "Clip highlights", 0.5, 0.0, 10.0)
                    .unit(Unit::Percent)
                    .step(0.01),
            )
            .param(
                ParamSpec::bool("per_channel", "Each channel", false)
                    .describe("Stretch channels on their own, which also removes colour casts."),
            )
            .param(
                ParamSpec::bool("midtones", "Center midtones", false).describe("Bring the average tone to mid-gray."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, image, p| {
            let auto = AutoLevels {
                clip_black: fraction(p, "clip_black"),
                clip_white: fraction(p, "clip_white"),
                per_channel: p.bool("per_channel"),
                midtones: p.bool("midtones"),
            };
            Ok(Some(auto.apply(image, cx.cancel)?))
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.equalize", 1, "Equalize")
            .describe(
                "Histogram equalization: spreads the tones evenly from black to white, measured on a 512-pixel proxy.",
            )
            .param(mode_param())
            .param(amount_param())
            .caps(Capabilities::GLOBAL),
        |cx, image, p| {
            let eq = Equalize {
                mode: mode(p),
                amount: fraction(p, "amount"),
            };
            Ok(if eq.amount <= 0.0 {
                None
            } else {
                Some(eq.apply(image, cx.cancel)?)
            })
        },
    ))?;

    r.register(node(
        NodeMeta::new("tone.clahe", 1, "CLAHE")
            .describe(
                "Contrast-limited adaptive histogram equalization (Zuiderveld 1994): brings out local detail \
                 before dithering. Tile maps come from a 512-pixel proxy so preview and export agree.",
            )
            .param(ParamSpec::int("tiles_x", "Across", 8, 1, 64).group("Tiles"))
            .param(ParamSpec::int("tiles_y", "Down", 8, 1, 64).group("Tiles"))
            .param(
                ParamSpec::float("clip_limit", "Clip limit", 3.0, 1.0, 40.0)
                    .log()
                    .describe("How much contrast a tile may add; 1 adds none, high values amplify noise."),
            )
            .param(mode_param())
            .param(amount_param())
            .caps(Capabilities::GLOBAL),
        |cx, image, p| {
            let clahe = Clahe {
                tiles: [p.u32("tiles_x"), p.u32("tiles_y")],
                clip_limit: p.f32("clip_limit"),
                mode: mode(p),
                amount: fraction(p, "amount"),
            };
            Ok(if clahe.amount <= 0.0 {
                None
            } else {
                Some(clahe.apply(image, cx.cancel)?)
            })
        },
    ))?;

    Ok(())
}
