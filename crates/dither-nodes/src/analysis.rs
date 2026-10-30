//! `analysis.*`: scopes and quality measures (§9.8, §15.2). Each draws a picture for the viewer
//! and sends numbers as signals, so measures can drive parameters or be read by tests and the UI.

use std::sync::Arc;

use dither_algo_analysis::{self as analysis, Channel, Csf, CsfModel};
use dither_base::{Image, Plane};
use dither_color::Indexed;
use dither_graph::node::{input, optional};
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, PortType, Registry, RegistryError, Signal, Value,
};

use crate::common::image;
use crate::signal::continuing;

fn failed(e: analysis::Error) -> NodeError {
    match e {
        analysis::Error::Cancelled(_) => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

fn picture(image: Image) -> Value {
    Value::Image(Arc::new(image))
}

fn scalar(v: f64) -> Value {
    Value::Signal(Signal::Scalar(if v.is_finite() { v } else { 0.0 }))
}

fn indexed_input(inputs: &[Option<Value>], i: usize) -> Result<(&Arc<Indexed>, u32), NodeError> {
    input(inputs, i, "indexed", |v| match v {
        Value::Indexed { image, scale } => Some((image, *scale)),
        _ => None,
    })
}

/// `image` at `width × height` by nearest neighbour, as the display enlarges dithered results.
fn nearest(image: &Image, width: u32, height: u32) -> Result<Image, NodeError> {
    let (sw, sh) = (u64::from(image.width()), u64::from(image.height()));
    let planes = image
        .planes()
        .iter()
        .map(|p| {
            Plane::from_fn(width, height, |x, y| {
                let sx = (u64::from(x) * sw / u64::from(width)) as u32;
                let sy = (u64::from(y) * sh / u64::from(height)) as u32;
                p.get(sx, sy)
            })
        })
        .collect();
    Image::new(image.layout(), image.transfer(), planes).map_err(NodeError::failed)
}

/// A plane enlarged `scale` times by nearest neighbour.
fn enlarge(plane: &Plane<f32>, scale: u32) -> Plane<f32> {
    let s = scale.max(1);
    if s == 1 {
        return plane.clone();
    }
    Plane::from_fn(plane.width() * s, plane.height() * s, |x, y| plane.get(x / s, y / s))
}

/// What a flicker measure keeps from frame to frame.
#[derive(Default)]
struct FlickerState {
    frame: Option<i64>,
    colors: Option<Plane<u32>>,
    source: Option<Arc<Image>>,
    heat: Option<Plane<f32>>,
}

fn colors_of(image: &Indexed) -> Plane<u32> {
    let palette: Vec<u32> = image
        .palette()
        .colors()
        .iter()
        .map(|c| u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b))
        .collect();
    image.indices().map(|i| palette[usize::from(i)])
}

fn flicker_frame(
    cx: &mut EvalCx<'_>,
    inputs: &[Option<Value>],
    tolerance: f32,
    memory: f32,
) -> Result<Vec<Value>, NodeError> {
    let (indexed, scale) = indexed_input(inputs, 0)?;
    let source = optional(inputs, 1, Value::as_image).cloned();
    let (w, h) = (indexed.width(), indexed.height());
    let colors = colors_of(indexed);
    let mut state: FlickerState = continuing(cx, |s: &FlickerState| s.frame);
    let fits = |p: &Plane<u32>| (p.width(), p.height()) == (w, h);
    let previous = state.colors.take().filter(fits);
    let mut heat = state
        .heat
        .take()
        .filter(|p| (p.width(), p.height()) == (w, h))
        .unwrap_or_else(|| Plane::new(w, h, 0.0));
    let rate = match &previous {
        Some(previous) => {
            let still = match (&state.source, &source) {
                (Some(a), Some(b)) if (a.width(), a.height()) == (b.width(), b.height()) => {
                    Some(analysis::still_regions(a, b, tolerance, w, h).map_err(failed)?)
                }
                _ => None,
            };
            let f = analysis::flicker(previous, &colors, still.as_ref()).map_err(failed)?;
            analysis::accumulate(&mut heat, &f.map, memory).map_err(failed)?;
            f.rate
        }
        None => 0.0,
    };
    cx.check()?;
    let map = analysis::heatmap(&enlarge(&heat, scale), 1.0);
    *cx.state::<FlickerState>() = FlickerState {
        frame: Some(cx.frame),
        colors: Some(colors),
        source,
        heat: Some(heat),
    };
    Ok(vec![picture(map), scalar(rate)])
}

fn picture_size() -> [ParamSpec; 2] {
    [
        ParamSpec::int("width", "Width", 256, 16, 4096).display_only(),
        ParamSpec::int("height", "Height", 128, 16, 4096).display_only(),
    ]
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("analysis.histogram", 1, "Histogram")
            .describe(
                "Counts pixels by tone (sRGB code values) for luminance, alpha or each color channel. The \
                 counts come out as a vector, channels one after another for RGB.",
            )
            .input("image", "Image", PortType::Image)
            .output("picture", "Picture", PortType::Image)
            .output("bins", "Counts", PortType::Signal)
            .param(ParamSpec::choice(
                "channel",
                "Channel",
                "luminance",
                &[
                    ("luminance", "Luminance"),
                    ("rgb", "Red, green and blue"),
                    ("red", "Red"),
                    ("green", "Green"),
                    ("blue", "Blue"),
                    ("alpha", "Alpha"),
                ],
            ))
            .param(ParamSpec::int("bins", "Bins", 256, 2, 4096).fixed())
            .param(ParamSpec::bool("log", "Logarithmic", false).display_only())
            .params(picture_size())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let channels: &[Channel] = match p.str("channel") {
                "rgb" => &[Channel::Red, Channel::Green, Channel::Blue],
                "red" => &[Channel::Red],
                "green" => &[Channel::Green],
                "blue" => &[Channel::Blue],
                "alpha" => &[Channel::Alpha],
                _ => &[Channel::Luminance],
            };
            let hist = analysis::histogram(image, channels, p.usize("bins"), cx.cancel).map_err(failed)?;
            let drawn = analysis::histogram_image(&hist, p.u32("width"), p.u32("height"), p.bool("log"));
            let counts: Vec<f64> = hist.bins.iter().flatten().map(|&c| c as f64).collect();
            Ok(vec![picture(drawn), Value::Signal(Signal::Vector(counts))])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.waveform", 1, "Waveform")
            .describe("A waveform monitor: each column's levels from black (bottom) to white (top).")
            .input("image", "Image", PortType::Image)
            .output("picture", "Picture", PortType::Image)
            .param(ParamSpec::bool("parade", "RGB parade", false))
            .param(
                ParamSpec::float("gain", "Brightness", 1.0, 0.05, 20.0)
                    .log()
                    .display_only(),
            )
            .params(picture_size())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let scope = analysis::waveform(
                image,
                p.u32("width"),
                p.u32("height"),
                p.bool("parade"),
                p.f32("gain"),
                cx.cancel,
            )
            .map_err(failed)?;
            Ok(vec![picture(scope)])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.vectorscope", 1, "Vectorscope")
            .describe("Colors by hue (around) and saturation (outwards), with marks for the 75 % primaries.")
            .input("image", "Image", PortType::Image)
            .output("picture", "Picture", PortType::Image)
            .param(ParamSpec::int("size", "Size", 256, 32, 4096).display_only())
            .param(
                ParamSpec::float("gain", "Brightness", 1.0, 0.05, 20.0)
                    .log()
                    .display_only(),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let scope = analysis::vectorscope(image, p.u32("size"), p.f32("gain"), cx.cancel).map_err(failed)?;
            Ok(vec![picture(scope)])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.error", 1, "Perceptual error")
            .describe(
                "How far a result looks from its original: both luminances low-pass filtered by a model of \
                 the eye's contrast sensitivity (Näsänen, 1984), then compared. Gives a heatmap, the mean \
                 squared error and the change in mean tone. A smaller result is enlarged by nearest \
                 neighbour first, as the display shows it.",
            )
            .input("original", "Original", PortType::Image)
            .input("result", "Result", PortType::Image)
            .output("heatmap", "Heatmap", PortType::Image)
            .output("error", "Error (MSE)", PortType::Signal)
            .output("tone", "Mean tone change", PortType::Signal)
            .param(ParamSpec::choice(
                "model",
                "Eye model",
                "nasanen",
                &[("nasanen", "Näsänen (exact)"), ("gaussian", "Gaussian (fast)")],
            ))
            .param(
                ParamSpec::float("pixels_per_degree", "Pixels per degree", 40.0, 1.0, 400.0)
                    .log()
                    .describe("About 40 for a screen at arm's length; more for a print seen from further away."),
            )
            .param(
                ParamSpec::float("luminance", "Adapting luminance", 11.0, 0.1, 1000.0)
                    .log()
                    .describe("cd/m²."),
            )
            .param(
                ParamSpec::bool("encoded", "Compare encoded", false)
                    .describe("Compare after the sRGB curve, which weighs errors in the shadows more."),
            )
            .param(
                ParamSpec::float("scale", "Heatmap range", 0.0, 0.0, 1.0)
                    .display_only()
                    .describe("The squared error shown at full brightness; 0 for the largest."),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let original = image(inputs, 0, "original")?;
            let mut result = image(inputs, 1, "result")?.clone();
            let size = (original.width(), original.height());
            if (result.width(), result.height()) != size {
                result = Arc::new(nearest(&result, size.0, size.1)?);
            }
            let csf = Csf {
                model: if p.str("model") == "gaussian" {
                    CsfModel::Gaussian
                } else {
                    CsfModel::Nasanen
                },
                pixels_per_degree: p.f32("pixels_per_degree"),
                luminance: p.f32("luminance"),
            };
            let e =
                analysis::perceptual_error(original, &result, &csf, p.bool("encoded"), cx.cancel).map_err(failed)?;
            let heat = analysis::heatmap(&e.heat, p.f32("scale"));
            Ok(vec![picture(heat), scalar(e.mse), scalar(e.mean.1 - e.mean.0)])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.flicker", 1, "Flicker")
            .describe(
                "How much a dithered video's pattern changes from frame to frame where the picture does not. \
                 With the source connected only still regions count; without it, every pixel does. Gives \
                 this frame's rate and a heatmap that remembers recent frames.",
            )
            .input("indexed", "Result", PortType::Indexed)
            .optional_input("source", "Source", PortType::Image)
            .output("heatmap", "Heatmap", PortType::Image)
            .output("rate", "Flicker rate", PortType::Signal)
            .param(
                ParamSpec::float("tolerance", "Still below", 0.02, 0.0, 0.5)
                    .describe("Source changes up to this much (in sRGB tone) count as still."),
            )
            .param(
                ParamSpec::float("memory", "Heatmap memory", 30.0, 1.0, 600.0)
                    .describe("About how many frames the heatmap averages over."),
            )
            .caps(Capabilities::GLOBAL.stateful(30)),
        |cx, inputs, p| flicker_frame(cx, inputs, p.f32("tolerance"), p.f32("memory")),
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.palette_usage", 1, "Palette usage")
            .describe("How many pixels use each palette entry, in palette order, as counts or fractions.")
            .input("indexed", "Result", PortType::Indexed)
            .output("usage", "Usage", PortType::Signal)
            .output("used", "Colors used", PortType::Signal)
            .param(ParamSpec::bool("fraction", "As fractions", true))
            .caps(Capabilities::GLOBAL),
        |_, inputs, p| {
            let (indexed, _) = indexed_input(inputs, 0)?;
            let counts = analysis::palette_usage(indexed);
            let total = indexed.indices().len().max(1) as f64;
            let used = counts.iter().filter(|&&c| c > 0).count();
            let usage = counts
                .iter()
                .map(|&c| if p.bool("fraction") { c as f64 / total } else { c as f64 })
                .collect();
            Ok(vec![Value::Signal(Signal::Vector(usage)), scalar(used as f64)])
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("analysis.char_usage", 1, "Character usage")
            .describe(
                "The entropy of a character grid's characters in bits per cell (0 for one character, log₂ n \
                 for n used equally), how evenly they are used (0 to 1), and how many there are.",
            )
            .input("grid", "Characters", PortType::CharGrid)
            .output("entropy", "Entropy", PortType::Signal)
            .output("evenness", "Evenness", PortType::Signal)
            .output("used", "Characters used", PortType::Signal)
            .caps(Capabilities::GLOBAL),
        |_, inputs, _| {
            let grid = input(inputs, 0, "grid", |v| match v {
                Value::CharGrid(g) => Some(g),
                _ => None,
            })?;
            let usage = analysis::char_usage(grid);
            Ok(vec![
                scalar(usage.entropy),
                scalar(usage.evenness()),
                scalar(usage.counts.len() as f64),
            ])
        },
    ))?;
    Ok(())
}
