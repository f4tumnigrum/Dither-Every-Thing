//! `fx.*`: display simulation (§9.7). Thin wrappers of `dither_algo_fx`, whose WGSL twins in
//! `shaders/` let the display worker run the same effects (§12.5).
//!
//! The effects work in output pixels and read absolute positions (cells, the screen's centre,
//! rows that glitch), so they are `Global`: a tile would not know where it sits. Cell-based looks
//! (pixel grid, LCD, LED) expect the result enlarged first, by `fx.upscale` or
//! `convert.indexed_to_image`, with the cell set to the enlargement.

use std::sync::Arc;

use dither_algo_fx::uniform::Choice;
use dither_algo_fx::{
    Crt, Eink, Film, Glitch, History, Lcd, Led, Mask, PixelGrid, Print, Seed, Shape, Upscale, cycle_indexed,
    parse_ranges, upscale_plane,
};
use dither_base::{CancelToken, Cancelled, Image};
use dither_color::Indexed;
use dither_color::Rgb8;
use dither_graph::node::input;
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError, Value,
};

use crate::common::{image, image_of, image_out, one};
use crate::convert::indexed_to_planes;

/// Frames a stateful effect replays after a seek. Persistence and ghosting fade geometrically, so
/// by then what is left of older frames is small (at the strongest settings, 0.95¹² ≈ 0.54 of a
/// change; the result is marked approximate until playback catches up).
const PREROLL: u32 = 12;

/// Every effect: display-stage, needing the whole input.
const EFFECT: Capabilities = Capabilities::GLOBAL.display_stage();

/// The most pixels an enlargement may make, so a large factor fails instead of exhausting memory.
const MAX_PIXELS: u64 = 1 << 28;

/// Refuses an enlargement of `width × height` by `factor` past [`MAX_PIXELS`].
fn check_size(width: u32, height: u32, factor: u32) -> Result<(), NodeError> {
    let pixels = u64::from(width) * u64::from(height) * u64::from(factor) * u64::from(factor);
    if pixels > MAX_PIXELS {
        return Err(NodeError::failed(format!(
            "{width}×{height} enlarged {factor} times is larger than an image may be"
        )));
    }
    Ok(())
}

fn f(p: &Params, id: &str) -> f32 {
    p.f32(id)
}

fn linear(p: &Params, id: &str) -> [f32; 3] {
    p.color(id).linear()
}

fn vec2(p: &Params, id: &str) -> [f32; 2] {
    p.vec2(id).map(|v| v as f32)
}

/// The frame as the effects' noise counts it: from 0, never negative.
fn frame(cx: &EvalCx<'_>) -> u32 {
    u32::try_from(cx.frame.max(0)).unwrap_or(u32::MAX)
}

fn seed(cx: &EvalCx<'_>, p: &Params) -> Seed {
    Seed(cx.seed_for(p.seed("seed"), false))
}

fn choice<C: Choice>(p: &Params, id: &str) -> Result<C, NodeError> {
    C::from_name(p.str(id)).ok_or_else(|| NodeError::failed(format!("{id}: no option {:?}", p.str(id))))
}

fn names<C: Choice>(labels: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    C::ALL.iter().zip(labels).map(|(c, label)| (c.name(), *label)).collect()
}

fn px(spec: ParamSpec) -> ParamSpec {
    spec.unit(Unit::Pixels)
}

/// Runs a stateless effect on input 0.
fn run(
    cx: &EvalCx<'_>,
    inputs: &[Option<Value>],
    effect: impl FnOnce(&Image, &CancelToken) -> Result<Image, Cancelled>,
) -> Result<Vec<Value>, NodeError> {
    let source = image(inputs, 0, "image")?;
    cx.check()?;
    image_out(effect(source, cx.cancel)?)
}

/// Runs a stateful effect on input 0 with the node's history.
fn run_stateful(
    cx: &mut EvalCx<'_>,
    inputs: &[Option<Value>],
    effect: impl FnOnce(&Image, &mut History, &CancelToken) -> Result<Image, Cancelled>,
) -> Result<Vec<Value>, NodeError> {
    let source = image(inputs, 0, "image")?;
    cx.check()?;
    let cancel = cx.cancel;
    // The history changes only when a frame completes, so a cancelled frame leaves it as it was.
    image_out(effect(source, cx.state::<History>(), cancel)?)
}

fn image_node(kind: &str, label: &str, description: &str) -> NodeMeta {
    NodeMeta::new(kind, 1, label)
        .describe(description)
        .input("image", "Image", PortType::Image)
        .output("image", "Image", PortType::Image)
}

fn seed_params() -> [ParamSpec; 1] {
    [ParamSpec::seed("seed", "Seed")]
}

fn register_upscale(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        image_node(
            "fx.upscale",
            "Upscale",
            "Enlarges by a whole factor, nearest neighbour: every pixel becomes an exact block.",
        )
        .param(ParamSpec::int("factor", "Factor", 2, 1, 16).fixed())
        .caps(EFFECT),
        |cx, inputs, p| {
            let source = image(inputs, 0, "image")?;
            let factor = p.u32("factor").max(1);
            check_size(source.width(), source.height(), factor)?;
            cx.check()?;
            image_out(dither_algo_fx::upscale(source, &Upscale { scale: factor }))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("fx.upscale_indexed", 1, "Upscale result")
            .describe("Shows a dithered result in its palette, enlarged by a whole factor with exact blocks.")
            .input("indexed", "Indexed", PortType::Indexed)
            .output("image", "Image", PortType::Image)
            .param(ParamSpec::int("factor", "Factor", 2, 1, 16).fixed())
            .param(
                ParamSpec::bool("pixel_size", "Include the pixel size", true)
                    .describe("Also enlarge by the result's pixel size, so 1× is the composition size."),
            )
            .caps(EFFECT),
        |cx, inputs, p| {
            let (indexed, scale) = input(inputs, 0, "indexed", |v| match v {
                Value::Indexed { image, scale } => Some((image, *scale)),
                _ => None,
            })?;
            cx.check()?;
            let pixel_size = if p.bool("pixel_size") { scale.max(1) } else { 1 };
            let factor = p.u32("factor").max(1).saturating_mul(pixel_size);
            check_size(indexed.width(), indexed.height(), factor)?;
            let enlarged = Indexed::new(upscale_plane(indexed.indices(), factor), indexed.palette().clone());
            image_out(image_of(indexed_to_planes(&enlarged, 1).to_vec(), None)?)
        },
    ))?;

    r.register(FnNode::new(
        image_node(
            "fx.pixel_grid",
            "Pixel grid",
            "Draws each cell as a square, round or LED dot on a background, with grid lines between.",
        )
        .param(px(ParamSpec::int("cell", "Cell size", 8, 1, 64)).describe("Set to the enlargement."))
        .param(ParamSpec::choice(
            "shape",
            "Shape",
            "square",
            &names::<Shape>(&["Square", "Round", "LED dot"]),
        ))
        .param(ParamSpec::float("fill", "Fill", 0.9, 0.0, 1.0).describe("The shape's size as a share of the cell."))
        .param(px(ParamSpec::float("softness", "Edge softness", 0.0, 0.0, 8.0)))
        .param(px(ParamSpec::float("grid", "Grid line width", 1.0, 0.0, 8.0)))
        .param(ParamSpec::float("grid_opacity", "Grid opacity", 0.5, 0.0, 1.0))
        .param(ParamSpec::color("grid_color", "Grid color", Rgb8::BLACK))
        .param(ParamSpec::color("background", "Background", Rgb8::BLACK))
        .caps(EFFECT),
        |cx, inputs, p| {
            let params = PixelGrid {
                cell: p.u32("cell"),
                shape: choice(p, "shape")?,
                fill: f(p, "fill"),
                softness: f(p, "softness"),
                grid: f(p, "grid"),
                grid_opacity: f(p, "grid_opacity"),
                grid_color: linear(p, "grid_color"),
                background: linear(p, "background"),
            };
            run(cx, inputs, |image, cancel| {
                dither_algo_fx::pixel_grid(image, &params, cancel)
            })
        },
    ))?;
    Ok(())
}

fn register_crt(r: &mut Registry) -> Result<(), RegistryError> {
    let geometry = "Tube";
    let light = "Light";
    let signal = "Signal";
    r.register(
        FnNode::new(
            image_node(
                "fx.crt",
                "CRT",
                "A cathode-ray tube: curved glass, scanlines, a phosphor mask, bloom, vignette, \
                 convergence error, interference and phosphor afterglow.",
            )
            .param(ParamSpec::float("curvature", "Curvature", 0.08, 0.0, 0.5).group(geometry))
            .param(
                px(ParamSpec::vec2(
                    "convergence",
                    "Convergence error",
                    [0.5, 0.0],
                    -4.0,
                    4.0,
                ))
                .describe("How far red lands from green; blue lands the other way.")
                .group(geometry),
            )
            .param(ParamSpec::float("scanlines", "Scanlines", 0.5, 0.0, 1.0).group(geometry))
            .param(px(ParamSpec::float("scanline_period", "Scanline spacing", 3.0, 1.0, 16.0)).group(geometry))
            .param(
                ParamSpec::choice(
                    "mask",
                    "Mask",
                    "aperture-grille",
                    &names::<Mask>(&["None", "Aperture grille", "Slot mask", "Shadow mask"]),
                )
                .group(geometry),
            )
            .param(ParamSpec::float("mask_strength", "Mask strength", 0.5, 0.0, 1.0).group(geometry))
            .param(px(ParamSpec::int("mask_scale", "Phosphor size", 1, 1, 8)).group(geometry))
            .param(ParamSpec::float("bloom", "Bloom", 0.3, 0.0, 2.0).group(light))
            .param(px(ParamSpec::float("bloom_radius", "Bloom radius", 4.0, 0.0, 32.0)).group(light))
            .param(ParamSpec::float("bloom_threshold", "Bloom threshold", 0.6, 0.0, 1.0).group(light))
            .param(
                ParamSpec::float("brightness", "Brightness", 1.3, 0.0, 4.0)
                    .describe("Makes up for the light the mask and scanlines take.")
                    .group(light),
            )
            .param(ParamSpec::float("vignette", "Vignette", 0.3, 0.0, 1.0).group(light))
            .param(
                ParamSpec::float("persistence", "Phosphor persistence", 0.0, 0.0, 0.95)
                    .describe("What the phosphors keep of the last frame: a lit pixel fades by this much each frame.")
                    .group(light),
            )
            .param(ParamSpec::float("interference", "Interference", 0.0, 0.0, 1.0).group(signal))
            .param(
                px(ParamSpec::float(
                    "interference_period",
                    "Hum bar height",
                    120.0,
                    1.0,
                    2048.0,
                ))
                .group(signal),
            )
            .param(
                ParamSpec::float("interference_speed", "Hum bar speed", 0.01, -1.0, 1.0)
                    .describe("Bars rolled per frame.")
                    .group(signal),
            )
            .param(ParamSpec::float("noise", "Snow", 0.0, 0.0, 1.0).group(signal))
            .params(seed_params())
            .caps(EFFECT.seeded().stateful(PREROLL)),
            |cx, inputs, p| {
                let params = Crt {
                    curvature: f(p, "curvature"),
                    convergence: vec2(p, "convergence"),
                    scanlines: f(p, "scanlines"),
                    scanline_period: f(p, "scanline_period"),
                    mask: choice(p, "mask")?,
                    mask_strength: f(p, "mask_strength"),
                    mask_scale: p.u32("mask_scale"),
                    bloom: f(p, "bloom"),
                    bloom_radius: f(p, "bloom_radius"),
                    bloom_threshold: f(p, "bloom_threshold"),
                    brightness: f(p, "brightness"),
                    vignette: f(p, "vignette"),
                    interference: f(p, "interference"),
                    interference_period: f(p, "interference_period"),
                    interference_speed: f(p, "interference_speed"),
                    noise: f(p, "noise"),
                    persistence: f(p, "persistence"),
                    seed: seed(cx, p),
                    frame: frame(cx),
                };
                run_stateful(cx, inputs, |image, history, cancel| {
                    dither_algo_fx::crt(image, &params, history, cancel)
                })
            },
        )
        .varies(|p: &Params| {
            p.f64("noise") > 0.0 || (p.f64("interference") > 0.0 && p.f64("interference_speed") != 0.0)
        }),
    )?;
    Ok(())
}

fn register_screens(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        image_node(
            "fx.lcd",
            "LCD",
            "A handheld's LCD: the gaps of its dot matrix, a backlight tint, light leaking through dark \
             pixels, the Game Boy Advance's colour and the ghosting of slow liquid crystals.",
        )
        .param(px(ParamSpec::int("cell", "Cell size", 4, 1, 64)).describe("Set to the enlargement."))
        .param(px(ParamSpec::float("gap", "Gap", 1.0, 0.0, 16.0)))
        .param(ParamSpec::float("grid_opacity", "Gap opacity", 0.4, 0.0, 1.0))
        .param(ParamSpec::color("grid_color", "Gap color", Rgb8::new(0xc4, 0xcf, 0xa1)))
        .param(ParamSpec::color("tint", "Backlight", Rgb8::WHITE))
        .param(ParamSpec::float("leak", "Light leak", 0.0, 0.0, 0.5))
        .param(
            ParamSpec::float("gba", "GBA colour", 0.0, 0.0, 1.0)
                .describe("The dark, washed-out colour of the original Game Boy Advance screen."),
        )
        .param(
            ParamSpec::float("ghosting", "Ghosting", 0.3, 0.0, 0.95)
                .describe("What each frame keeps of the last; the Game Boy's screen was famously slow."),
        )
        .caps(EFFECT.stateful(PREROLL)),
        |cx, inputs, p| {
            let params = Lcd {
                cell: p.u32("cell"),
                gap: f(p, "gap"),
                grid_opacity: f(p, "grid_opacity"),
                grid_color: linear(p, "grid_color"),
                tint: linear(p, "tint"),
                leak: f(p, "leak"),
                gba: f(p, "gba"),
                ghosting: f(p, "ghosting"),
            };
            run_stateful(cx, inputs, |image, history, cancel| {
                dither_algo_fx::lcd(image, &params, history, cancel)
            })
        },
    ))?;

    r.register(FnNode::new(
        image_node(
            "fx.led",
            "LED matrix",
            "A board of round LEDs with a few brightness steps each, unlit LEDs still faintly visible.",
        )
        .param(px(ParamSpec::int("cell", "Cell size", 8, 1, 64)).describe("Set to the enlargement."))
        .param(ParamSpec::float("radius", "LED size", 0.35, 0.0, 0.75).describe("Radius as a share of the cell."))
        .param(px(ParamSpec::float("softness", "Edge softness", 0.5, 0.0, 8.0)))
        .param(ParamSpec::int("levels", "Brightness steps", 16, 0, 256).describe("0 for continuous brightness."))
        .param(ParamSpec::float("off", "Unlit glow", 0.04, 0.0, 0.5))
        .param(ParamSpec::float("glow", "Halo", 0.15, 0.0, 1.0))
        .param(ParamSpec::color("background", "Board", Rgb8::new(0x08, 0x08, 0x08)))
        .caps(EFFECT),
        |cx, inputs, p| {
            let params = Led {
                cell: p.u32("cell"),
                radius: f(p, "radius"),
                softness: f(p, "softness"),
                levels: p.u32("levels"),
                off: f(p, "off"),
                glow: f(p, "glow"),
                background: linear(p, "background"),
            };
            run(cx, inputs, |image, cancel| dither_algo_fx::led(image, &params, cancel))
        },
    ))?;

    r.register(FnNode::new(
        image_node(
            "fx.eink",
            "E-ink",
            "An electronic-paper panel: few gray levels between a gray black and a dim white, muted \
             colour, and ghosts of earlier pages until a full refresh.",
        )
        .param(ParamSpec::int("levels", "Gray levels", 16, 0, 256).describe("0 for no limit."))
        .param(ParamSpec::float("black", "Black", 0.04, 0.0, 1.0).describe("Reflectance of black, linear light."))
        .param(ParamSpec::float("white", "White", 0.6, 0.0, 1.0).describe("Reflectance of white, linear light."))
        .param(ParamSpec::float("saturation", "Colour", 0.0, 0.0, 1.0).describe("0 for a gray panel."))
        .param(ParamSpec::float("ghosting", "Ghosting", 0.25, 0.0, 0.95))
        .param(ParamSpec::int("refresh", "Full refresh every", 0, 0, 600).describe("Frames; 0 never."))
        .caps(EFFECT.stateful(PREROLL)),
        |cx, inputs, p| {
            let params = Eink {
                levels: p.u32("levels"),
                black: f(p, "black"),
                white: f(p, "white"),
                saturation: f(p, "saturation"),
                ghosting: f(p, "ghosting"),
                refresh: p.u32("refresh"),
                frame: frame(cx),
            };
            run_stateful(cx, inputs, |image, history, cancel| {
                dither_algo_fx::eink(image, &params, history, cancel)
            })
        },
    ))?;
    Ok(())
}

fn register_looks(r: &mut Registry) -> Result<(), RegistryError> {
    let plates = "Plates";
    let ink = "Ink";
    let paper = "Paper";
    r.register(
        FnNode::new(
            image_node(
                "fx.print",
                "Print",
                "Ink on paper: misregistered plates, dot gain, ink bleeding into the paper, Riso grain, \
                 opaque overprinting, paper colour, texture and fibres. Red, green and blue stand for \
                 the cyan, magenta and yellow plates.",
            )
            .param(px(ParamSpec::vec2("misregister_c", "Cyan offset", [0.0, 0.0], -16.0, 16.0)).group(plates))
            .param(
                px(ParamSpec::vec2(
                    "misregister_m",
                    "Magenta offset",
                    [1.0, 0.0],
                    -16.0,
                    16.0,
                ))
                .group(plates),
            )
            .param(
                px(ParamSpec::vec2(
                    "misregister_y",
                    "Yellow offset",
                    [0.0, 1.0],
                    -16.0,
                    16.0,
                ))
                .group(plates),
            )
            .param(
                ParamSpec::float("dot_gain", "Dot gain", 0.1, 0.0, 0.5)
                    .describe("How much midtones darken as dots spread.")
                    .group(ink),
            )
            .param(ParamSpec::float("bleed", "Ink bleed", 0.3, 0.0, 1.0).group(ink))
            .param(px(ParamSpec::float("bleed_radius", "Bleed radius", 1.5, 0.0, 16.0)).group(ink))
            .param(ParamSpec::float("grain", "Riso grain", 0.2, 0.0, 1.0).group(ink))
            .param(ParamSpec::bool("animate", "New grain every frame", false).group(ink))
            .param(
                ParamSpec::float("overprint", "Opaque ink", 0.0, 0.0, 1.0)
                    .describe("0 mixes inks like ideal transparent ones; 1 lets each cover the ones below.")
                    .group(ink),
            )
            .param(ParamSpec::color("paper", "Paper", Rgb8::new(0xf4, 0xef, 0xe4)).group(paper))
            .param(ParamSpec::float("texture", "Texture", 0.08, 0.0, 1.0).group(paper))
            .param(px(ParamSpec::float("texture_scale", "Texture size", 3.0, 1.0, 64.0)).group(paper))
            .param(ParamSpec::float("fibres", "Fibres", 0.15, 0.0, 1.0).group(paper))
            .param(px(ParamSpec::float("fibre_length", "Fibre length", 14.0, 2.0, 128.0)).group(paper))
            .params(seed_params())
            .caps(EFFECT.seeded()),
            |cx, inputs, p| {
                let params = Print {
                    misregister_c: vec2(p, "misregister_c"),
                    misregister_m: vec2(p, "misregister_m"),
                    misregister_y: vec2(p, "misregister_y"),
                    dot_gain: f(p, "dot_gain"),
                    bleed: f(p, "bleed"),
                    bleed_radius: f(p, "bleed_radius"),
                    grain: f(p, "grain"),
                    overprint: f(p, "overprint"),
                    paper: linear(p, "paper"),
                    texture: f(p, "texture"),
                    texture_scale: f(p, "texture_scale"),
                    fibres: f(p, "fibres"),
                    fibre_length: f(p, "fibre_length"),
                    seed: seed(cx, p),
                    frame: if p.bool("animate") { frame(cx) } else { 0 },
                };
                run(cx, inputs, |image, cancel| {
                    dither_algo_fx::print(image, &params, cancel)
                })
            },
        )
        .varies(|p: &Params| p.bool("animate") && p.f64("grain") > 0.0),
    )?;

    r.register(
        FnNode::new(
            image_node(
                "fx.film",
                "Film",
                "Film grain that is new in every frame, chromatic aberration of the lens, and halation: \
                 the red glow around highlights from light scattered back through the emulsion.",
            )
            .param(ParamSpec::float("grain", "Grain", 0.15, 0.0, 1.0))
            .param(px(ParamSpec::float("grain_size", "Grain size", 1.5, 1.0, 16.0)))
            .param(ParamSpec::float("grain_color", "Colour grain", 0.3, 0.0, 1.0))
            .param(px(ParamSpec::float(
                "aberration",
                "Chromatic aberration",
                1.0,
                -16.0,
                16.0,
            )))
            .param(ParamSpec::float("halation", "Halation", 0.25, 0.0, 2.0))
            .param(px(ParamSpec::float(
                "halation_radius",
                "Halation radius",
                8.0,
                0.0,
                64.0,
            )))
            .param(ParamSpec::float(
                "halation_threshold",
                "Halation threshold",
                0.7,
                0.0,
                1.0,
            ))
            .param(ParamSpec::color(
                "halation_color",
                "Halation colour",
                Rgb8::new(0xff, 0x5a, 0x28),
            ))
            .params(seed_params())
            .caps(EFFECT.seeded()),
            |cx, inputs, p| {
                let params = Film {
                    grain: f(p, "grain"),
                    grain_size: f(p, "grain_size"),
                    grain_color: f(p, "grain_color"),
                    aberration: f(p, "aberration"),
                    halation: f(p, "halation"),
                    halation_radius: f(p, "halation_radius"),
                    halation_threshold: f(p, "halation_threshold"),
                    halation_color: linear(p, "halation_color"),
                    seed: seed(cx, p),
                    frame: frame(cx),
                };
                run(cx, inputs, |image, cancel| dither_algo_fx::film(image, &params, cancel))
            },
        )
        .varies(|p: &Params| p.f64("grain") > 0.0),
    )?;

    r.register(
        FnNode::new(
            image_node(
                "fx.glitch",
                "Glitch",
                "Digital damage: red and blue shifted apart, scanlines jittered sideways, blocks displaced.",
            )
            .param(px(ParamSpec::vec2("shift", "Channel shift", [2.0, 0.0], -32.0, 32.0)))
            .param(px(ParamSpec::float("jitter", "Line jitter", 4.0, 0.0, 128.0)))
            .param(ParamSpec::float("jitter_rate", "Jittered lines", 0.1, 0.0, 1.0))
            .param(px(ParamSpec::int("jitter_height", "Line height", 1, 1, 64)))
            .param(px(ParamSpec::int("block_width", "Block width", 32, 1, 512)))
            .param(px(ParamSpec::int("block_height", "Block height", 8, 1, 512)))
            .param(ParamSpec::float("block_rate", "Displaced blocks", 0.05, 0.0, 1.0))
            .param(px(ParamSpec::float("block_shift", "Block shift", 16.0, 0.0, 256.0)))
            .param(ParamSpec::bool("animate", "New glitches every frame", true))
            .params(seed_params())
            .caps(EFFECT.seeded()),
            |cx, inputs, p| {
                let params = Glitch {
                    shift: vec2(p, "shift"),
                    jitter: f(p, "jitter"),
                    jitter_rate: f(p, "jitter_rate"),
                    jitter_height: p.u32("jitter_height"),
                    block: [p.u32("block_width"), p.u32("block_height")],
                    block_rate: f(p, "block_rate"),
                    block_shift: f(p, "block_shift"),
                    seed: seed(cx, p),
                    frame: if p.bool("animate") { frame(cx) } else { 0 },
                };
                run(cx, inputs, |image, cancel| {
                    dither_algo_fx::glitch(image, &params, cancel)
                })
            },
        )
        .varies(|p: &Params| p.bool("animate")),
    )?;
    Ok(())
}

fn register_cycle(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("fx.palette_cycle", 1, "Palette cycling")
            .describe(
                "Rotates ranges of a result's palette over time while its indices stay, as Mark Ferrari \
                 animated water and fire. Costs nothing but a new palette per frame.",
            )
            .input("indexed", "Indexed", PortType::Indexed)
            .output("indexed", "Result", PortType::Indexed)
            .param(
                ParamSpec::string("ranges", "Ranges", "1-15:4", false)
                    .describe("Comma-separated low-high:steps per second, such as 16-31:4, 32-47:-2.5."),
            )
            .param(ParamSpec::float("speed", "Speed", 1.0, -16.0, 16.0).describe("Multiplies every range's speed."))
            .param(ParamSpec::bool("blend", "Blend steps", false).describe("Fade between steps instead of jumping."))
            .caps(Capabilities::POINTWISE.display_stage().time_varying()),
        |cx, inputs, p| {
            let (indexed, scale) = input(inputs, 0, "indexed", |v| match v {
                Value::Indexed { image, scale } => Some((image, *scale)),
                _ => None,
            })?;
            let speed = p.f64("speed");
            let ranges: Vec<_> = parse_ranges(p.str("ranges"), p.bool("blend"))
                .map_err(NodeError::failed)?
                .into_iter()
                .map(|r| dither_algo_fx::Range {
                    speed: r.speed * speed,
                    ..r
                })
                .collect();
            cx.check()?;
            one(Value::Indexed {
                image: Arc::new(cycle_indexed(indexed, &ranges, cx.time.to_f64())),
                scale,
            })
        },
    ))?;
    Ok(())
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_upscale(r)?;
    register_crt(r)?;
    register_screens(r)?;
    register_looks(r)?;
    register_cycle(r)?;
    Ok(())
}
