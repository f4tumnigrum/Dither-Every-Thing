//! `halftone.*`: quantizing images to a palette.
//!
//! `halftone.dither` holds every named method in one node; the others give each family its own
//! panel: thresholds, ordered maps (with a threshold-map port), noise, error diffusion, dot
//! diffusion, arbitrary-palette mixing (Yliluoma, Knoll), patterns, DBS, channels and inks, and two
//! stateful nodes for video.

use std::sync::Arc;

use dither_algo_halftone::{
    ALGORITHMS, Adaptive, ChannelModel, Channels, Coefficients, Dbs, Diffusion, DotDiffusion, Family, KERNELS, Kernel,
    LineScreen, Local, Map, Mask, Matrix, Method, Mix, Mixing, Modulation, Options, Patterns, Quantize, Riemersma,
    Spot, Stability, ToneRamp, Variable, blue_noise, channels, dbs, dither, hysteresis, inks, method, pattern,
    stable_diffusion,
};
use dither_base::Plane;
use dither_color::{Indexed, Nearest, Palette, Rgb8, Space};
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Quality, Registry, RegistryError,
    Value,
};
use serde_json::json;

use crate::common::{SCALE, colors, matte_param, one, palette, scale_param, space, space_param, tones, working};

/// `mode`: tone for ramps, nearest color for the rest.
pub fn mode_param() -> ParamSpec {
    ParamSpec::choice(
        "mode",
        "Match by",
        "auto",
        &[("auto", "Automatic"), ("tone", "Tone"), ("color", "Nearest color")],
    )
    .describe("Tone suits ramps of one hue (grays, Game Boy greens); nearest color suits the rest.")
}

/// Whether to quantize by tone for this mode and palette.
pub fn by_tone(params: &Params, palette: &Palette) -> bool {
    match params.str("mode") {
        "tone" => true,
        "color" => false,
        _ => palette.is_ramp(),
    }
}

/// The parameters shared by every quantizing node, in panel order: palette, mode, space, pixel
/// size, matte.
pub fn quantize_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::palette("palette", "Palette", "1bit"),
        mode_param(),
        space_param(),
        scale_param(),
        matte_param(),
    ]
}

/// What a quantizing node works on: input 0 at the working resolution as tones or colors, against
/// the palette from input 1 or the parameter.
struct Prepared {
    palette: Palette,
    scale: u32,
    input: Input,
}

enum Input {
    Tone { tone: Plane<f32>, ramp: ToneRamp },
    Color { planes: [Plane<f32>; 3], nearest: Nearest },
}

impl Prepared {
    fn new(cx: &EvalCx<'_>, inputs: &[Option<Value>], params: &Params) -> Result<Self, NodeError> {
        let palette = palette(inputs, 1, params, "palette");
        let tone = by_tone(params, &palette);
        Self::with(cx, inputs, params, palette, tone)
    }

    /// Against `palette`, by tone or not.
    fn with(
        cx: &EvalCx<'_>,
        inputs: &[Option<Value>],
        params: &Params,
        palette: Palette,
        tone: bool,
    ) -> Result<Self, NodeError> {
        let scale = params.u32(SCALE).max(1);
        let image = working(cx, inputs, 0, scale, params.color("matte"))?;
        let space: Space = space(params);
        let planes = image.color_planes();
        let input = if tone {
            Input::Tone {
                tone: tones(planes, space),
                ramp: ToneRamp::new(&palette, space),
            }
        } else {
            Input::Color {
                planes: colors(planes, space),
                nearest: Nearest::new(&palette, space),
            }
        };
        Ok(Self { palette, scale, input })
    }

    fn quantize(&self) -> Quantize<'_> {
        match &self.input {
            Input::Tone { tone, ramp } => Quantize::Tone { input: tone, ramp },
            Input::Color {
                planes: [a, b, c],
                nearest,
            } => Quantize::Color {
                input: [a, b, c],
                nearest,
            },
        }
    }

    fn is_tone(&self) -> bool {
        matches!(self.input, Input::Tone { .. })
    }

    /// The tones and the palette as a ramp, whatever the mode: for methods that only work on tones.
    fn tones(
        &self,
        cx: &EvalCx<'_>,
        inputs: &[Option<Value>],
        params: &Params,
    ) -> Result<(Plane<f32>, ToneRamp), NodeError> {
        match &self.input {
            Input::Tone { tone, ramp } => Ok((tone.clone(), ramp.clone())),
            Input::Color { .. } => {
                let image = working(cx, inputs, 0, self.scale, params.color("matte"))?;
                let space = space(params);
                Ok((tones(image.color_planes(), space), ToneRamp::new(&self.palette, space)))
            }
        }
    }

    fn indexed(&self, indices: Plane<u8>) -> Value {
        indexed(indices, self.palette.clone(), self.scale)
    }
}

fn indexed(indices: Plane<u8>, palette: Palette, scale: u32) -> Value {
    Value::Indexed {
        image: Arc::new(Indexed::new(indices, palette)),
        scale,
    }
}

fn failed(e: dither_algo_halftone::Error) -> NodeError {
    match e {
        dither_algo_halftone::Error::Cancelled(_) => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

/// Runs `method` on input 0 at the working resolution against the palette from input 1 or the
/// parameter: the body of every node built on [`dither_algo_halftone::dither`].
pub fn quantize(
    cx: &EvalCx<'_>,
    inputs: &[Option<Value>],
    params: &Params,
    method: &Method,
) -> Result<Vec<Value>, NodeError> {
    let prepared = Prepared::new(cx, inputs, params)?;
    let indices = dither(prepared.quantize(), method, [0, 0], cx.cancel).map_err(failed)?;
    one(prepared.indexed(indices))
}

fn options(cx: &EvalCx<'_>, p: &Params) -> Options {
    Options {
        threshold: p.f32("threshold"),
        seed: cx.seed_for(p.seed("seed"), false),
        frame: if p.bool("animate") { cx.frame.max(0) as u32 } else { 0 },
        serpentine: p.bool("serpentine"),
        strength: p.f32("strength"),
        clamp: (p.f32("clamp") > 0.0).then(|| p.f32("clamp")),
        spread: (p.f32("spread") > 0.0).then(|| p.f32("spread")),
        blue_noise_size: p.u32("blue_noise_size"),
        dot_size: p.u32("dot_size"),
    }
}

/// Options for nodes that have only some of `halftone.dither`'s parameters: the rest at defaults.
fn some_options(cx: &EvalCx<'_>, p: &Params) -> Options {
    let has = |id: &str| !p.get(id).is_null();
    let defaults = Options::default();
    Options {
        threshold: if has("threshold") {
            p.f32("threshold")
        } else {
            defaults.threshold
        },
        seed: cx.seed_for(if has("seed") { p.seed("seed") } else { 0 }, false),
        frame: if has("animate") && p.bool("animate") {
            cx.frame.max(0) as u32
        } else {
            0
        },
        serpentine: if has("serpentine") {
            p.bool("serpentine")
        } else {
            defaults.serpentine
        },
        strength: if has("strength") {
            p.f32("strength")
        } else {
            defaults.strength
        },
        clamp: (has("clamp") && p.f32("clamp") > 0.0).then(|| p.f32("clamp")),
        spread: (has("spread") && p.f32("spread") > 0.0).then(|| p.f32("spread")),
        blue_noise_size: if has("blue_noise_size") {
            p.u32("blue_noise_size")
        } else {
            defaults.blue_noise_size
        },
        dot_size: if has("dot_size") {
            p.u32("dot_size")
        } else {
            defaults.dot_size
        },
    }
}

fn named(name: &str, options: &Options) -> Result<Method, NodeError> {
    method(name, options).ok_or_else(|| NodeError::failed(format!("no method {name:?}")))
}

fn animated(p: &Params) -> bool {
    !p.get("animate").is_null() && p.bool("animate")
}

fn seed_params() -> [ParamSpec; 2] {
    [
        ParamSpec::seed("seed", "Seed"),
        ParamSpec::bool("animate", "New noise every frame", false),
    ]
}

fn spread_param() -> ParamSpec {
    ParamSpec::float("spread", "Spread", 0.0, 0.0, 2.0)
        .describe("How far patterns reach between colors; 0 for the palette's spacing.")
}

/// A threshold map from the port at `port`, if one is connected.
fn port_map(inputs: &[Option<Value>], port: usize) -> Option<Arc<Matrix>> {
    match inputs.get(port).and_then(Option::as_ref)? {
        Value::ThresholdMap(map) => Matrix::from_map(map).map(Arc::new),
        _ => None,
    }
}

/// Bayer matrices for nodes that offer them.
const BAYERS: &[(&str, &str)] = &[
    ("bayer-2", "Bayer 2×2"),
    ("bayer-4", "Bayer 4×4"),
    ("bayer-8", "Bayer 8×8"),
    ("bayer-16", "Bayer 16×16"),
];

fn bayer(name: &str) -> Matrix {
    Matrix::bayer(match name {
        "bayer-2" => 1,
        "bayer-4" => 2,
        "bayer-16" => 4,
        _ => 3,
    })
}

fn register_threshold(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("halftone.threshold", 1, "Threshold")
            .describe("Splits tones at a threshold, or at Otsu's thresholds from the image's histogram.")
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::bool("auto", "Automatic (Otsu)", false)
                    .describe("Thresholds that best separate the image's tones, one class per color."),
            )
            .param(ParamSpec::float("threshold", "Threshold", 0.5, 0.0, 1.0).when("auto", &[json!(false)]))
            .params(quantize_params())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            if p.bool("auto") {
                quantize(cx, inputs, p, &Method::Otsu)
            } else {
                quantize(cx, inputs, p, &named("threshold", &some_options(cx, p))?)
            }
        },
    ))?;
    r.register(FnNode::new(
        NodeMeta::new("halftone.adaptive_threshold", 1, "Adaptive threshold")
            .describe("A threshold from each pixel's neighbourhood: line art, documents and uneven light.")
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(ParamSpec::choice(
                "method",
                "Method",
                "sauvola",
                &[
                    ("mean", "Local mean"),
                    ("sauvola", "Sauvola (2000)"),
                    ("bradley", "Bradley (2007)"),
                ],
            ))
            .param(
                ParamSpec::int("radius", "Radius", 15, 1, 256)
                    .describe("How far the neighbourhood reaches, in working pixels."),
            )
            .param(
                ParamSpec::float("offset", "Offset", 0.02, -0.5, 0.5)
                    .describe("How far below the local mean a pixel may be and stay light.")
                    .when("method", &[json!("mean")]),
            )
            .param(
                ParamSpec::float("k", "Sensitivity", 0.2, 0.0, 1.0)
                    .describe("Sauvola's k: higher darkens less in flat areas.")
                    .when("method", &[json!("sauvola")]),
            )
            .param(
                ParamSpec::float("t", "Margin", 0.15, 0.0, 0.9)
                    .describe("How far below the local mean, as a fraction, a pixel turns dark.")
                    .when("method", &[json!("bradley")]),
            )
            .params(quantize_params())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let local = match p.str("method") {
                "mean" => Local::Mean {
                    offset: p.f32("offset"),
                },
                "bradley" => Local::Bradley { t: p.f32("t") },
                _ => Local::Sauvola {
                    k: p.f32("k"),
                    range: 0.5,
                },
            };
            let adaptive = Adaptive {
                local,
                radius: p.u32("radius").max(1),
            };
            quantize(cx, inputs, p, &Method::Adaptive(adaptive))
        },
    ))
}

fn register_ordered(r: &mut Registry) -> Result<(), RegistryError> {
    let mut maps: Vec<(&str, &str)> = BAYERS.to_vec();
    maps.extend([
        ("dot-round", "Round dots"),
        ("dot-diamond", "Diamond dots"),
        ("dot-square", "Square dots"),
        ("dot-line", "Line dots"),
        ("line-screen", "Line screen"),
    ]);
    let dots = [
        json!("dot-round"),
        json!("dot-diamond"),
        json!("dot-square"),
        json!("dot-line"),
    ];
    r.register(FnNode::new(
        NodeMeta::new("halftone.ordered", 1, "Ordered")
            .describe(
                "A threshold map tiled over the image: Bayer, clustered dots, a line screen, or any map on the port. \
                 Multi-level palettes dither between neighbouring levels.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .optional_input("map", "Threshold map", PortType::ThresholdMap)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::choice("pattern", "Pattern", "bayer-8", &maps)
                    .describe("Ignored while a threshold map is connected."),
            )
            .param(ParamSpec::int("dot_size", "Dot size", 8, 2, 64).when("pattern", &dots))
            .param(ParamSpec::float("period", "Line spacing", 6.0, 1.0, 64.0).when("pattern", &[json!("line-screen")]))
            .param(
                ParamSpec::float("angle", "Angle", 45.0, -180.0, 180.0)
                    .unit(dither_graph::param::Unit::Degrees)
                    .when("pattern", &[json!("line-screen")]),
            )
            .param(spread_param())
            .params(quantize_params())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let spread = (p.f32("spread") > 0.0).then(|| p.f32("spread"));
            let method = if let Some(matrix) = port_map(inputs, 2) {
                Method::Ordered {
                    map: Map::Matrix(matrix),
                    spread,
                }
            } else {
                match p.str("pattern") {
                    "line-screen" => Method::Mask {
                        mask: Mask::LineScreen(LineScreen::new(p.f32("period"), p.f32("angle"))),
                        spread,
                    },
                    name if name.starts_with("dot-") => {
                        let spot = match name {
                            "dot-diamond" => Spot::Diamond,
                            "dot-square" => Spot::Square,
                            "dot-line" => Spot::Line,
                            _ => Spot::Round,
                        };
                        Method::Ordered {
                            map: Map::Matrix(Arc::new(Matrix::clustered(p.u32("dot_size").clamp(2, 64), spot))),
                            spread,
                        }
                    }
                    name => Method::Ordered {
                        map: Map::Matrix(Arc::new(bayer(name))),
                        spread,
                    },
                }
            };
            quantize(cx, inputs, p, &method)
        },
    ))?;
    let noises: Vec<(&str, &str)> = ALGORITHMS
        .iter()
        .filter(|a| a.family == Family::Noise)
        .map(|a| (a.name, a.description))
        .collect();
    let tiles = [json!("blue-noise"), json!("stbn")];
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.noise", 1, "Noise")
                .describe("Thresholds from noise: white, triangular, blue, gradient, R2 or spatiotemporal blue.")
                .input("image", "Image", PortType::Image)
                .optional_input("palette", "Palette", PortType::Palette)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::choice("noise", "Noise", "blue-noise", &noises))
                .param(ParamSpec::int("blue_noise_size", "Noise tile", 64, 16, 128).when("noise", &tiles))
                .param(spread_param())
                .params(quantize_params())
                .params(seed_params())
                .caps(Capabilities::GLOBAL.seeded()),
            |cx, inputs, p| quantize(cx, inputs, p, &named(p.str("noise"), &some_options(cx, p))?),
        )
        .varies(animated),
    )?;
    Ok(())
}

/// Methods of the diffusion node besides the kernels.
const DIFFUSION_EXTRAS: &[(&str, &str)] = &[
    ("ostromoukhov", "Ostromoukhov (2001): variable coefficients"),
    (
        "zhou-fang",
        "Zhou & Fang (2003): variable coefficients, modulated threshold",
    ),
    ("riemersma", "Riemersma (1998): along a Hilbert curve"),
    ("custom", "Custom kernel"),
];

fn diffusion_method(cx: &EvalCx<'_>, p: &Params) -> Result<Method, NodeError> {
    let seed = cx.seed_for(p.seed("seed"), false);
    let frame = if p.bool("animate") { cx.frame.max(0) as u32 } else { 0 };
    let clamp = (p.f32("clamp") > 0.0).then(|| p.f32("clamp"));
    let (serpentine, strength) = (p.bool("serpentine"), p.f32("strength"));
    let kernel = match p.str("kernel") {
        "ostromoukhov" | "zhou-fang" => {
            let coefficients = if p.str("kernel") == "ostromoukhov" {
                Coefficients::Ostromoukhov
            } else {
                Coefficients::ZhouFang
            };
            return Ok(Method::Variable(Variable {
                serpentine,
                strength,
                clamp,
                seed,
                frame,
                ..Variable::new(coefficients)
            }));
        }
        "riemersma" => return Ok(Method::Riemersma(Riemersma { strength })),
        "custom" => Kernel::parse("custom", p.str("custom_kernel")).map_err(NodeError::failed)?,
        name => Kernel::by_name(name)
            .ok_or_else(|| NodeError::failed(format!("no kernel {name:?}")))?
            .clone(),
    };
    let amount = p.f32("amount");
    let modulation = match p.str("modulation") {
        "white-noise" => Modulation::Map {
            map: Mask::Map(Map::WhiteNoise { seed, frame }),
            amount,
        },
        "blue-noise" => Modulation::Map {
            map: Mask::Map(Map::Matrix(blue_noise(64, seed))),
            amount,
        },
        "bayer" => Modulation::Map {
            map: Mask::Map(Map::Matrix(Arc::new(Matrix::bayer(3)))),
            amount,
        },
        "edges" => Modulation::EdgeEnhance { amount },
        _ => Modulation::None,
    };
    Ok(Method::Diffusion(Diffusion {
        serpentine,
        strength,
        clamp,
        modulation,
        ..Diffusion::new(&kernel)
    }))
}

fn register_diffusion(r: &mut Registry) -> Result<(), RegistryError> {
    let mut kernels: Vec<(&str, &str)> = KERNELS
        .iter()
        .map(|k| {
            let description = ALGORITHMS
                .iter()
                .find(|a| a.name == k.name())
                .map_or(k.name(), |a| a.description);
            (k.name(), description)
        })
        .collect();
    kernels.extend_from_slice(DIFFUSION_EXTRAS);
    let modulated: Vec<serde_json::Value> = KERNELS
        .iter()
        .map(|k| json!(k.name()))
        .chain([json!("custom")])
        .collect();
    let serpentine: Vec<serde_json::Value> = kernels
        .iter()
        .filter(|(name, _)| *name != "riemersma")
        .map(|(name, _)| json!(name))
        .collect();
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.diffusion", 1, "Error diffusion")
                .describe(
                    "Passes each pixel's error on to the pixels after it: classic kernels, your own, variable \
                     coefficients, or a Hilbert-curve scan.",
                )
                .input("image", "Image", PortType::Image)
                .optional_input("palette", "Palette", PortType::Palette)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::choice("kernel", "Kernel", "floyd-steinberg", &kernels))
                .param(
                    ParamSpec::string("custom_kernel", "Weights", "- * 7\n3 5 1\n/16", true)
                        .describe(
                            "Rows of weights, * for the current pixel (first row), - for empty cells and /N for \
                             the divisor; without /N the weights pass on all of the error.",
                        )
                        .when("kernel", &[json!("custom")]),
                )
                .param(ParamSpec::bool("serpentine", "Serpentine", true).when("kernel", &serpentine))
                .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.5))
                .param(
                    ParamSpec::float("clamp", "Error limit", 0.0, 0.0, 1.0)
                        .describe("The most error a pixel passes on; 0 for no limit.")
                        .when("kernel", &serpentine),
                )
                .param(
                    ParamSpec::choice(
                        "modulation",
                        "Threshold",
                        "none",
                        &[
                            ("none", "Fixed"),
                            ("blue-noise", "Blue noise (hybrid)"),
                            ("white-noise", "White noise"),
                            ("bayer", "Bayer 8×8"),
                            ("edges", "Edge enhancement (Eschbach–Knox)"),
                        ],
                    )
                    .describe("Noise in the threshold breaks up worms; an input-dependent one sharpens edges.")
                    .when("kernel", &modulated),
                )
                .param(
                    ParamSpec::float("amount", "Amount", 0.5, 0.0, 2.0)
                        .describe("Palette steps from the lowest threshold to the highest; for edges, the gain.")
                        .when("kernel", &modulated),
                )
                .params(quantize_params())
                .params(seed_params())
                .caps(Capabilities::GLOBAL.seeded()),
            |cx, inputs, p| quantize(cx, inputs, p, &diffusion_method(cx, p)?),
        )
        .varies(animated),
    )?;
    r.register(FnNode::new(
        NodeMeta::new("halftone.dot_diffusion", 1, "Dot diffusion")
            .describe("Knuth's dot diffusion (1987): error passes between classes of an 8×8 tile; parallel.")
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.5))
            .params(quantize_params())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let method = Method::DotDiffusion(DotDiffusion {
                strength: p.f32("strength"),
                ..DotDiffusion::default()
            });
            quantize(cx, inputs, p, &method)
        },
    ))?;
    Ok(())
}

/// The map a mixing node orders its plans by: the port's, else a Bayer matrix. The plan size is
/// the map's cell count, at most 256.
fn mixing_mask(inputs: &[Option<Value>], p: &Params) -> (Mask, u32) {
    let matrix = port_map(inputs, 2).unwrap_or_else(|| Arc::new(bayer(p.str("pattern"))));
    let cells = (matrix.width() * matrix.height()).clamp(2, 256);
    (Mask::Map(Map::Matrix(matrix)), cells)
}

fn register_mixing(r: &mut Registry) -> Result<(), RegistryError> {
    let mixing = |kind: &str, label: &str, description: &str| {
        NodeMeta::new(kind, 1, label)
            .describe(description)
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .optional_input("map", "Threshold map", PortType::ThresholdMap)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::choice("pattern", "Pattern", "bayer-8", BAYERS)
                    .describe("Ignored while a threshold map is connected."),
            )
    };
    r.register(FnNode::new(
        mixing(
            "halftone.yliluoma",
            "Yliluoma",
            "Ordered dithering for any palette (Yliluoma): each color becomes a mix of palette colors.",
        )
        .param(ParamSpec::choice(
            "algorithm",
            "Algorithm",
            "2",
            &[("1", "1: best pair"), ("2", "2: many colors")],
        ))
        .params(quantize_params())
        .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let (mask, size) = mixing_mask(inputs, p);
            let mixing = if p.str("algorithm") == "1" {
                Mixing::Yliluoma1
            } else {
                Mixing::Yliluoma2
            };
            run_mix(cx, inputs, p, &Mix { mixing, mask, size })
        },
    ))?;
    r.register(FnNode::new(
        mixing(
            "halftone.knoll",
            "Knoll",
            "Thomas Knoll's pattern dithering for any palette. Adobe's patent on it (US6606166) expired in 2019.",
        )
        .param(
            ParamSpec::float("multiplier", "Error multiplier", 0.5, 0.0, 1.0)
                .describe("How much of the error so far each candidate corrects: higher mixes more colors."),
        )
        .params(quantize_params())
        .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let (mask, size) = mixing_mask(inputs, p);
            let mixing = Mixing::Knoll {
                multiplier: p.f32("multiplier"),
            };
            run_mix(cx, inputs, p, &Mix { mixing, mask, size })
        },
    ))?;
    Ok(())
}

fn run_mix(cx: &EvalCx<'_>, inputs: &[Option<Value>], p: &Params, mix: &Mix) -> Result<Vec<Value>, NodeError> {
    let prepared = Prepared::new(cx, inputs, p)?;
    let indices = dither_algo_halftone::mix(prepared.quantize(), mix, [0, 0], cx.cancel).map_err(failed)?;
    one(prepared.indexed(indices))
}

fn register_pattern(r: &mut Registry) -> Result<(), RegistryError> {
    let kernels: Vec<(&str, &str)> = KERNELS.iter().map(|k| (k.name(), k.name())).collect();
    r.register(FnNode::new(
        NodeMeta::new("halftone.pattern", 1, "Pattern")
            .describe(
                "Draws the image in cells, each with the tile whose tone matches: Bayer patterns, growing dots, \
                 or your own strip of tiles.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .optional_input("tiles", "Tiles", PortType::Image)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::choice(
                    "tiles",
                    "Tiles",
                    "bayer-4",
                    &[
                        ("bayer-2", "Bayer 2×2 (5 tiles)"),
                        ("bayer-4", "Bayer 4×4 (17 tiles)"),
                        ("bayer-8", "Bayer 8×8 (65 tiles)"),
                        ("dots", "Growing dots"),
                    ],
                )
                .describe("Ignored while a strip of tiles is connected."),
            )
            .param(ParamSpec::int("dot_size", "Dot size", 6, 2, 16).when("tiles", &[json!("dots")]))
            .param(
                ParamSpec::int("count", "Tiles in the strip", 8, 1, 256)
                    .describe("A connected strip is cut into this many tiles side by side."),
            )
            .param(ParamSpec::choice(
                "feedback",
                "Between cells",
                "diffusion",
                &[
                    ("none", "Nearest tile"),
                    ("ordered", "Ordered (Bayer)"),
                    ("diffusion", "Error diffusion"),
                ],
            ))
            .param(
                ParamSpec::choice("kernel", "Kernel", "floyd-steinberg", &kernels)
                    .when("feedback", &[json!("diffusion")]),
            )
            .params(quantize_params())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let space = space(p);
            let patterns = match inputs.get(2).and_then(Option::as_ref).and_then(Value::as_image) {
                Some(strip) => Patterns::from_strip(&tones(strip.color_planes(), space), p.u32("count"))
                    .ok_or_else(|| NodeError::failed("the strip's width does not divide into that many tiles"))?,
                None => match p.str("tiles") {
                    "dots" => {
                        let size = p.u32("dot_size").clamp(2, 16);
                        let matrix = Matrix::clustered(size, Spot::Round);
                        Patterns::from_matrix(&matrix, ((size * size + 1) as usize).min(256))
                    }
                    name => {
                        let matrix = bayer(name);
                        let cells = (matrix.width() * matrix.height()) as usize;
                        Patterns::from_matrix(&matrix, (cells + 1).min(256))
                    }
                },
            };
            let feedback = match p.str("feedback") {
                "none" => named("nearest", &Options::default())?,
                "ordered" => named("bayer-4", &Options::default())?,
                _ => {
                    let kernel = Kernel::by_name(p.str("kernel")).unwrap_or(&KERNELS[0]);
                    Method::Diffusion(Diffusion::new(kernel))
                }
            };
            let palette = palette(inputs, 1, p, "palette");
            let prepared = Prepared::with(cx, inputs, p, palette, true)?;
            let (tone, ramp) = prepared.tones(cx, inputs, p)?;
            let indices = pattern(&tone, &patterns, &ramp, &feedback, cx.cancel).map_err(failed)?;
            one(prepared.indexed(indices))
        },
    ))
}

/// Passes in a draft, so dragging a slider stays responsive.
const DRAFT_PASSES: u32 = 2;

fn register_dbs(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("halftone.dbs", 1, "Direct binary search")
            .describe(
                "Analoui & Allebach's iterative halftoning against a model of the eye: slow, and the finest. \
                 Shows each pass as it finishes. Colors are matched by tone.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::float("sigma", "Viewing blur", 1.3, 0.5, 4.0)
                    .describe("The eye's blur in working pixels: larger for prints seen up close."),
            )
            .param(ParamSpec::int("passes", "Passes", 12, 1, 64))
            .param(ParamSpec::bool("swaps", "Swap pixels", true).describe("Slower, and keeps tones while moving dots."))
            .param(ParamSpec::seed("seed", "Seed"))
            .params(quantize_params())
            .caps(Capabilities::GLOBAL.progressive().seeded()),
        |cx, inputs, p| {
            let palette = palette(inputs, 1, p, "palette");
            let prepared = Prepared::with(cx, inputs, p, palette, true)?;
            let (tone, ramp) = prepared.tones(cx, inputs, p)?;
            let mut passes = p.u32("passes").max(1);
            if cx.quality == Quality::Draft {
                passes = passes.min(DRAFT_PASSES);
            }
            let settings = Dbs {
                sigma: p.f32("sigma"),
                passes,
                swaps: p.bool("swaps"),
                seed: cx.seed_for(p.seed("seed"), false),
            };
            let report = |pass: u32, partial: &Plane<u8>| {
                if pass < passes {
                    cx.partial(&prepared.indexed(partial.clone()));
                }
                !cx.cancel.is_cancelled()
            };
            let indices = dbs(&tone, &ramp, &settings, report, cx.cancel).map_err(NodeError::from)?;
            cx.check()?;
            one(prepared.indexed(indices))
        },
    ))
}

/// Names of `halftone.dither` that work channel by channel and along a tone ramp.
fn tone_methods() -> Vec<(&'static str, &'static str)> {
    ALGORITHMS
        .iter()
        .filter(|a| a.family != Family::Optimization)
        .map(|a| (a.name, a.description))
        .collect()
}

fn register_color(r: &mut Registry) -> Result<(), RegistryError> {
    let methods = tone_methods();
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.channels", 1, "Channels")
                .describe(
                    "Dithers red, green and blue (or cyan, magenta and yellow) each on its own, to a palette of \
                     every combination of their levels.",
                )
                .input("image", "Image", PortType::Image)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::choice(
                    "model",
                    "Channels",
                    "rgb",
                    &[("rgb", "RGB (light)"), ("cmy", "CMY (ink)")],
                ))
                .param(ParamSpec::int("levels_1", "Levels R / C", 2, 2, 16))
                .param(ParamSpec::int("levels_2", "Levels G / M", 2, 2, 16))
                .param(ParamSpec::int("levels_3", "Levels B / Y", 2, 2, 16))
                .param(ParamSpec::choice("algorithm", "Method", "bayer-8", &methods))
                .param(ParamSpec::choice(
                    "space",
                    "Space",
                    "srgb",
                    &[("srgb", "sRGB (gamma)"), ("linear", "Linear light")],
                ))
                .param(scale_param())
                .param(matte_param())
                .param(ParamSpec::int("dot_size", "Dot size", 8, 2, 64))
                .params(seed_params())
                .caps(Capabilities::GLOBAL.seeded()),
            |cx, inputs, p| {
                let level = |id: &str| p.u32(id).clamp(2, 16) as u8;
                let c = Channels {
                    model: if p.str("model") == "cmy" {
                        ChannelModel::Cmy
                    } else {
                        ChannelModel::Rgb
                    },
                    levels: [level("levels_1"), level("levels_2"), level("levels_3")],
                    method: named(p.str("algorithm"), &some_options(cx, p))?,
                };
                let space = if p.str("space") == "linear" {
                    Space::Linear
                } else {
                    Space::Srgb
                };
                let scale = p.u32(SCALE).max(1);
                let image = working(cx, inputs, 0, scale, p.color("matte"))?;
                let [a, b, d] = colors(image.color_planes(), space);
                let indices = channels([&a, &b, &d], &c, [0, 0], cx.cancel).map_err(failed)?;
                one(indexed(indices, c.palette(space), scale))
            },
        )
        .varies(animated),
    )?;
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.duotone", 1, "Duotone")
                .describe("One to three inks on paper, with their overprints, dithered along the image's tones.")
                .input("image", "Image", PortType::Image)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::int("inks", "Inks", 2, 1, 3))
                .param(ParamSpec::color("paper", "Paper", Rgb8::new(0xf4, 0xf1, 0xea)))
                .param(ParamSpec::color("ink_1", "Ink 1", Rgb8::new(0x1d, 0x35, 0x57)))
                .param(
                    ParamSpec::color("ink_2", "Ink 2", Rgb8::new(0xe6, 0x39, 0x46)).when("inks", &[json!(2), json!(3)]),
                )
                .param(ParamSpec::color("ink_3", "Ink 3", Rgb8::new(0xf4, 0xa2, 0x61)).when("inks", &[json!(3)]))
                .param(
                    ParamSpec::bool("overprint", "Overprint", true)
                        .describe("Overlapping inks make colors of their own, as on a press."),
                )
                .param(ParamSpec::choice("algorithm", "Method", "blue-noise", &methods))
                .param(space_param())
                .param(scale_param())
                .param(matte_param())
                .param(ParamSpec::int("dot_size", "Dot size", 8, 2, 64))
                .params(seed_params())
                .caps(Capabilities::GLOBAL.seeded()),
            |cx, inputs, p| {
                let count = p.u32("inks").clamp(1, 3) as usize;
                let colors: Vec<Rgb8> = ["ink_1", "ink_2", "ink_3"][..count]
                    .iter()
                    .map(|id| p.color(id))
                    .collect();
                let palette = inks(p.color("paper"), &colors, p.bool("overprint"));
                let method = named(p.str("algorithm"), &some_options(cx, p))?;
                let prepared = Prepared::with(cx, inputs, p, palette, true)?;
                let indices = dither(prepared.quantize(), &method, [0, 0], cx.cancel).map_err(failed)?;
                one(prepared.indexed(indices))
            },
        )
        .varies(animated),
    )?;
    Ok(())
}

/// Frames replayed after a seek so held pixels settle as they would have.
const PREROLL: u32 = 8;

/// The last frame of a stateful node, and what it was quantized against.
#[derive(Default)]
struct Held {
    against: Option<(Palette, bool, Space)>,
    indices: Option<Plane<u8>>,
}

#[derive(Default)]
struct Stable {
    against: Option<(Palette, bool, Space)>,
    stability: Stability,
}

fn register_temporal(r: &mut Registry) -> Result<(), RegistryError> {
    let methods: Vec<(&str, &str)> = ALGORITHMS
        .iter()
        .filter(|a| {
            let ordered = matches!(a.family, Family::Threshold | Family::Ordered | Family::Noise)
                && method(a.name, &Options::default())
                    .is_some_and(|m| matches!(m, Method::Ordered { .. } | Method::Mask { .. }))
                && a.name != "tpdf";
            ordered || KERNELS.iter().any(|k| k.name() == a.name)
        })
        .map(|a| (a.name, a.description))
        .collect();
    let diffusion: Vec<serde_json::Value> = KERNELS.iter().map(|k| json!(k.name())).collect();
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.hysteresis", 1, "Hysteresis")
                .describe(
                    "Video without flicker: a pixel keeps last frame's color until the best color beats it by \
                     more than the margin.",
                )
                .input("image", "Image", PortType::Image)
                .optional_input("palette", "Palette", PortType::Palette)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::choice("algorithm", "Method", "floyd-steinberg", &methods))
                .param(
                    ParamSpec::float("margin", "Margin", 0.25, 0.0, 1.0)
                        .describe("In palette steps: higher holds more and follows motion later."),
                )
                .param(ParamSpec::bool("serpentine", "Serpentine", true).when("algorithm", &diffusion))
                .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.5).when("algorithm", &diffusion))
                .param(spread_param())
                .param(ParamSpec::int("dot_size", "Dot size", 8, 2, 64))
                .params(quantize_params())
                .params(seed_params())
                .caps(Capabilities::GLOBAL.seeded().stateful(PREROLL)),
            |cx, inputs, p| {
                let method = named(p.str("algorithm"), &some_options(cx, p))?;
                let prepared = Prepared::new(cx, inputs, p)?;
                let against = (prepared.palette.clone(), prepared.is_tone(), space(p));
                let held = std::mem::take(cx.state::<Held>());
                let previous = held.indices.filter(|_| held.against.as_ref() == Some(&against));
                let indices = hysteresis(
                    prepared.quantize(),
                    &method,
                    previous.as_ref(),
                    p.f32("margin"),
                    [0, 0],
                    cx.cancel,
                )
                .map_err(failed)?;
                *cx.state::<Held>() = Held {
                    against: Some(against),
                    indices: Some(indices.clone()),
                };
                one(prepared.indexed(indices))
            },
        )
        .varies(animated),
    )?;
    let kernels: Vec<(&str, &str)> = KERNELS.iter().map(|k| (k.name(), k.name())).collect();
    r.register(FnNode::new(
        NodeMeta::new("halftone.stable_diffusion", 1, "Stable diffusion")
            .describe(
                "Error diffusion for video: pixels whose input held still keep their color and their error; only \
                 the rest diffuse again.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(ParamSpec::choice("kernel", "Kernel", "floyd-steinberg", &kernels))
            .param(
                ParamSpec::float("tolerance", "Still within", 0.01, 0.0, 0.2)
                    .describe("How far an input may move between frames and still count as still."),
            )
            .param(ParamSpec::bool("serpentine", "Serpentine", true))
            .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.5))
            .params(quantize_params())
            .caps(Capabilities::GLOBAL.stateful(PREROLL)),
        |cx, inputs, p| {
            let kernel = Kernel::by_name(p.str("kernel")).unwrap_or(&KERNELS[0]);
            let d = Diffusion {
                serpentine: p.bool("serpentine"),
                strength: p.f32("strength"),
                ..Diffusion::new(kernel)
            };
            let prepared = Prepared::new(cx, inputs, p)?;
            let against = (prepared.palette.clone(), prepared.is_tone(), space(p));
            let state = cx.state::<Stable>();
            if state.against.as_ref() != Some(&against) {
                state.stability.clear();
                state.against = Some(against);
            }
            let mut stability = std::mem::take(&mut state.stability);
            let result = stable_diffusion(prepared.quantize(), &d, p.f32("tolerance"), &mut stability, cx.cancel);
            cx.state::<Stable>().stability = stability;
            one(prepared.indexed(result.map_err(failed)?))
        },
    ))?;
    Ok(())
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    let names: Vec<(&str, &str)> = ALGORITHMS.iter().map(|a| (a.name, a.description)).collect();
    let diffusion: Vec<serde_json::Value> = ALGORITHMS
        .iter()
        .filter(|a| a.family == Family::Diffusion)
        .map(|a| json!(a.name))
        .collect();
    r.register(
        FnNode::new(
            NodeMeta::new("halftone.dither", 1, "Dither")
                .describe("Every classic method in one node: threshold, ordered, noise and error diffusion.")
                .input("image", "Image", PortType::Image)
                .optional_input("palette", "Palette", PortType::Palette)
                .output("indexed", "Result", PortType::Indexed)
                .param(ParamSpec::choice("algorithm", "Method", "floyd-steinberg", &names))
                .params(quantize_params())
                .param(
                    ParamSpec::float("threshold", "Threshold", 0.5, 0.0, 1.0).when("algorithm", &[json!("threshold")]),
                )
                .param(ParamSpec::bool("serpentine", "Serpentine", true).when("algorithm", &diffusion))
                .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.5).when("algorithm", &diffusion))
                .param(
                    ParamSpec::float("clamp", "Error limit", 0.0, 0.0, 1.0)
                        .describe("The most error a pixel passes on; 0 for no limit.")
                        .when("algorithm", &diffusion),
                )
                .param(
                    ParamSpec::float("spread", "Spread", 0.0, 0.0, 2.0)
                        .describe("How far ordered patterns reach between colors; 0 for the palette's spacing."),
                )
                .param(ParamSpec::int("dot_size", "Dot size", 8, 2, 64))
                .param(ParamSpec::int("blue_noise_size", "Noise tile", 64, 16, 256))
                .param(ParamSpec::seed("seed", "Seed"))
                .param(ParamSpec::bool("animate", "New noise every frame", false))
                .caps(Capabilities::GLOBAL.seeded()),
            |cx, inputs, p| {
                let options = options(cx, p);
                let method = method(p.str("algorithm"), &options)
                    .ok_or_else(|| NodeError::failed(format!("no method {:?}", p.str("algorithm"))))?;
                quantize(cx, inputs, p, &method)
            },
        )
        .varies(|p: &Params| p.bool("animate")),
    )?;
    register_threshold(r)?;
    register_ordered(r)?;
    register_diffusion(r)?;
    register_mixing(r)?;
    register_pattern(r)?;
    register_dbs(r)?;
    register_color(r)?;
    register_temporal(r)?;
    Ok(())
}
