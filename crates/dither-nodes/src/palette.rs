//! `palette.*`: making palettes from images and rules, editing them, cycling them over time,
//! recoloring indexed results, and quantizing under the limits of retro hardware (design §9.2).

use std::sync::Arc;

use dither_algo_filter::resize;
use dither_algo_palette::hardware::{self, Dither, Mode};
use dither_algo_palette::{Harmony, Method, Settings, SortKey};
use dither_base::{Image, Plane, Transfer};
use dither_color::{Indexed, Metric, Palette, Rgb8, Space};
use dither_graph::node::input;
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError, Value,
};
use serde_json::json;

use crate::common::{self, SCALE, matte_param, one, scale_param, working};

/// Statistics are taken on a copy whose long side is at most this, so preview and export, which
/// see the image at different sizes, get the same palette (design §7.3).
pub const PROXY_SIDE: u32 = 512;

/// The size of the statistics proxy for an image of `width × height`.
pub fn proxy_size(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= PROXY_SIDE {
        return (width, height);
    }
    let scale = f64::from(PROXY_SIDE) / f64::from(long);
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).clamp(1, PROXY_SIDE);
    (side(width), side(height))
}

/// `image` shrunk to the statistics proxy, by area. Color is averaged premultiplied, so
/// transparent pixels do not tint their neighbours.
fn proxy(image: &Image) -> Image {
    let (w, h) = proxy_size(image.width(), image.height());
    if (w, h) == (image.width(), image.height()) {
        return image.clone();
    }
    let color = image.color_planes();
    let Some(alpha) = image.alpha() else {
        let planes = color.iter().map(|p| resize(p, w, h)).collect();
        return Image::new(image.layout(), Transfer::Linear, planes).expect("same layout");
    };
    let small_alpha = resize(alpha, w, h);
    let mut planes: Vec<Plane<f32>> = color
        .iter()
        .map(|p| {
            let premultiplied = Plane::from_vec(
                p.width(),
                p.height(),
                p.as_slice().iter().zip(alpha.as_slice()).map(|(v, a)| v * a).collect(),
            )
            .expect("same size");
            let mut small = resize(&premultiplied, w, h);
            for (v, &a) in small.as_mut_slice().iter_mut().zip(small_alpha.as_slice()) {
                *v = if a > 0.0 { *v / a } else { 0.0 };
            }
            small
        })
        .collect();
    planes.push(small_alpha);
    Image::new(image.layout(), Transfer::Linear, planes).expect("same layout")
}

/// The proxy of input `i`, shared through the cache with every node that takes one.
fn proxy_of(cx: &EvalCx<'_>, inputs: &[Option<Value>], i: usize) -> Result<Arc<Image>, NodeError> {
    let source = common::image(inputs, i, "image")?;
    let (w, h) = proxy_size(source.width(), source.height());
    if (w, h) == (source.width(), source.height()) {
        return Ok(source.clone());
    }
    let value = cx.derive(i, "palette-proxy", &[u64::from(w), u64::from(h)], || {
        Ok(Value::Image(Arc::new(proxy(source))))
    })?;
    value
        .as_image()
        .cloned()
        .ok_or_else(|| NodeError::failed("proxy image"))
}

/// The opaque pixels of an image as 8-bit sRGB.
fn pixels_of(image: &Image) -> Vec<Rgb8> {
    dither_algo_palette::pixels(image.color_planes(), image.alpha())
}

/// A comma-separated list of colors; empty for none.
fn color_list(text: &str) -> Result<Vec<Rgb8>, NodeError> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| Rgb8::parse(item).ok_or_else(|| NodeError::failed(format!("{item:?} is not a color"))))
        .collect()
}

fn palette_input(inputs: &[Option<Value>], i: usize, name: &str) -> Result<Arc<Palette>, NodeError> {
    input(inputs, i, name, Value::as_palette).cloned()
}

fn palette_out(palette: Palette) -> Result<Vec<Value>, NodeError> {
    one(Value::Palette(Arc::new(palette)))
}

fn failed(e: dither_algo_palette::Error) -> NodeError {
    match e {
        dither_algo_palette::Error::Cancelled(_) => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

fn metric_param(id: &str) -> ParamSpec {
    let options: Vec<(&str, &str)> = Metric::ALL.iter().map(|m| (m.name(), m.label())).collect();
    ParamSpec::choice(id, "Distance", Metric::default().name(), &options)
}

fn metric(p: &Params, id: &str) -> Metric {
    Metric::from_name(p.str(id)).unwrap_or_default()
}

fn generate(cx: &mut EvalCx<'_>, inputs: &[Option<Value>], p: &Params) -> Result<Vec<Value>, NodeError> {
    let mut locked = color_list(p.str("locked"))?;
    if let Some(port) = inputs.get(1).and_then(Option::as_ref).and_then(Value::as_palette) {
        locked.splice(0..0, port.colors().iter().copied());
    }
    if p.str("method") == "unique" {
        // A palette image: every pixel counts, at full size.
        let image = common::image(inputs, 0, "image")?;
        let mut colors = locked;
        colors.extend(pixels_of(image));
        return palette_out(Palette::from_pixels(colors).map_err(NodeError::failed)?);
    }
    let method = Method::from_name(p.str("method")).unwrap_or_default();
    let image = proxy_of(cx, inputs, 0)?;
    cx.check()?;
    let settings = Settings {
        count: p.usize("count"),
        locked,
        seed: cx.seed_for(p.seed("seed"), false),
        sample_factor: p.u32("sample"),
    };
    let palette = dither_algo_palette::generate(&pixels_of(&image), method, &settings, cx.cancel).map_err(failed)?;
    palette_out(palette)
}

fn hardware_node(cx: &mut EvalCx<'_>, inputs: &[Option<Value>], p: &Params) -> Result<Vec<Value>, NodeError> {
    let mode = Mode::from_name(p.str("mode")).unwrap_or_default();
    let scale = p.u32(SCALE).max(1);
    let image = working(cx, inputs, 0, scale, p.color("matte"))?;
    let planes = common::rgb_planes(&image);
    let options = hardware::Options {
        space: Space::from_name(p.str("space")).unwrap_or(Space::Oklab),
        dither: Dither::from_name(p.str("dither")).unwrap_or_default(),
        strength: p.f32("strength"),
        serpentine: p.bool("serpentine"),
        seed: cx.seed_for(p.seed("seed"), false),
    };
    let result = hardware::solve([&planes[0], &planes[1], &planes[2]], mode, &options, cx.cancel).map_err(failed)?;
    let palette = Arc::new(result.palette.clone());
    Ok(vec![
        Value::Indexed {
            image: Arc::new(Indexed::new(result.indices, result.palette)),
            scale,
        },
        Value::Palette(palette),
    ])
}

/// The indices of `indexed` with colors from `palette`; indices past its end keep their colors.
pub fn remap(indexed: &Indexed, palette: &Palette) -> Indexed {
    let mut colors = palette.colors().to_vec();
    let old = indexed.palette().colors();
    if colors.len() < old.len() {
        colors.extend_from_slice(&old[colors.len()..]);
    }
    colors.truncate(dither_color::MAX_COLORS);
    let palette = Palette::new(colors).expect("1 to 256 colors");
    Indexed::new(indexed.indices().clone(), palette)
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    let mut methods: Vec<(&str, &str)> = Method::ALL.iter().map(|m| (m.name(), m.label())).collect();
    methods.push(("unique", "Every color (palette image)"));
    r.register(FnNode::new(
        NodeMeta::new("palette.generate", 1, "Palette from image")
            .describe(
                "Chooses colors for an image: median cut, Wu, octree, k-means in OKLab or NeuQuant, measured on a \
                 512-pixel copy so preview and export agree. Locked colors always stay.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("locked", "Locked colors", PortType::Palette)
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::choice(
                "method",
                "Method",
                Method::default().name(),
                &methods,
            ))
            .param(ParamSpec::int("count", "Colors", 16, 1, 256).fixed())
            .param(
                ParamSpec::string("locked", "Locked colors", "", false)
                    .describe("Colors the palette must keep, as #rrggbb separated by commas."),
            )
            .param(ParamSpec::seed("seed", "Seed").when("method", &[json!("kmeans")]))
            .param(
                ParamSpec::int("sample", "Sampling", 10, 1, 30)
                    .describe("NeuQuant learns from one pixel in this many: 1 is best and slowest.")
                    .when("method", &[json!("neuquant")]),
            )
            .caps(Capabilities::GLOBAL.seeded()),
        generate,
    ))?;

    let schemes: Vec<&str> = Harmony::ALL.iter().map(|h| h.name()).collect();
    r.register(FnNode::new(
        NodeMeta::new("palette.harmony", 1, "Color harmony")
            .describe("Colors around a base by hue in OKLCH, keeping its lightness and chroma.")
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::color("base", "Base color", Rgb8::new(0xd0, 0x50, 0x40)))
            .param(ParamSpec::names("scheme", "Scheme", "complementary", &schemes))
            .param(
                ParamSpec::float("angle", "Angle", 30.0, 5.0, 90.0)
                    .unit(dither_graph::param::Unit::Degrees)
                    .when(
                        "scheme",
                        &[json!("analogous"), json!("split-complementary"), json!("tetradic")],
                    ),
            )
            .param(
                ParamSpec::int("shades", "Shades", 1, 1, 16)
                    .describe("Each hue as a ramp of this many lightness steps, darkest first."),
            ),
        |_, _, p| {
            let scheme = Harmony::from_name(p.str("scheme")).unwrap_or_default();
            let base = dither_algo_palette::harmony(p.color("base"), scheme, p.f32("angle"));
            let shades = p.usize("shades").max(1);
            if shades == 1 {
                return palette_out(base);
            }
            let mut colors = Vec::new();
            for &c in base.colors() {
                let [_, chroma, hue] = dither_color::linear_to_oklch(c.linear());
                for s in 0..shades {
                    let l = (s as f32 + 1.0) / (shades as f32 + 1.0);
                    colors.push(dither_algo_palette::oklch_in_gamut([l, chroma, hue]));
                }
            }
            colors.truncate(dither_color::MAX_COLORS);
            palette_out(Palette::new(colors).map_err(NodeError::failed)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.ramp", 1, "Ramp")
            .describe("Colors evenly spaced through key colors, interpolated in OKLab.")
            .optional_input("colors", "Key colors", PortType::Palette)
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::palette("colors", "Key colors", "#000000,#ffffff"))
            .param(ParamSpec::int("count", "Colors", 8, 1, 256)),
        |_, inputs, p| {
            let keys = common::palette(inputs, 0, p, "colors");
            let ramp = dither_algo_palette::ramp_through(keys.colors(), p.usize("count")).map_err(failed)?;
            palette_out(ramp)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.uniform", 1, "Uniform grid")
            .describe("Every combination of evenly spaced levels per channel: 6-6-6 is web-safe, 8-8-4 is RGB332.")
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::int("red", "Red levels", 6, 1, 256))
            .param(ParamSpec::int("green", "Green levels", 6, 1, 256))
            .param(ParamSpec::int("blue", "Blue levels", 6, 1, 256)),
        |_, _, p| {
            let levels = [p.usize("red"), p.usize("green"), p.usize("blue")];
            palette_out(dither_algo_palette::uniform(levels).map_err(failed)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.grays", 1, "Grays")
            .describe("Grays from black to white, evenly spaced in code values, linear light or perceived lightness.")
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::int("count", "Levels", 4, 2, 256))
            .param(ParamSpec::choice(
                "space",
                "Even in",
                "srgb",
                &[
                    ("srgb", "sRGB code values"),
                    ("linear", "Linear light"),
                    ("oklab", "Lightness (OKLab)"),
                ],
            )),
        |_, _, p| {
            let space = Space::from_name(p.str("space")).unwrap_or_default();
            palette_out(dither_algo_palette::grays(p.usize("count"), space).map_err(failed)?)
        },
    ))?;

    let keys: Vec<&str> = SortKey::ALL.iter().map(|k| k.name()).collect();
    r.register(FnNode::new(
        NodeMeta::new("palette.sort", 1, "Sort palette")
            .describe("Orders colors by hue, lightness or chroma in OKLCH.")
            .input("palette", "Palette", PortType::Palette)
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::names("by", "Sort by", "lightness", &keys))
            .param(ParamSpec::bool("reverse", "Reverse", false)),
        |_, inputs, p| {
            let palette = palette_input(inputs, 0, "palette")?;
            let key = SortKey::from_name(p.str("by")).unwrap_or_default();
            palette_out(dither_algo_palette::sort(&palette, key, p.bool("reverse")))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.merge", 1, "Merge palettes")
            .describe("The first palette, then the colors of the second that it does not have.")
            .input("a", "Palette", PortType::Palette)
            .input("b", "Added colors", PortType::Palette)
            .output("palette", "Palette", PortType::Palette)
            .param(
                ParamSpec::float("distance", "Merge closer than", 0.0, 0.0, 50.0)
                    .describe("Added colors this close to a kept one are left out; 0 leaves out only exact repeats."),
            )
            .param(metric_param("metric")),
        |_, inputs, p| {
            let (a, b) = (palette_input(inputs, 0, "a")?, palette_input(inputs, 1, "b")?);
            let merged = dither_algo_palette::merge(&a, &b);
            let threshold = p.f32("distance");
            if threshold <= 0.0 {
                return palette_out(merged);
            }
            let keep: Vec<bool> = (0..merged.len()).map(|i| i < a.len()).collect();
            palette_out(dither_algo_palette::dedupe(
                &merged,
                metric(p, "metric"),
                threshold,
                &keep,
            ))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.cycle", 1, "Palette cycling")
            .describe("Rotates a range of colors over time, for color-cycling animation.")
            .optional_input("palette", "Palette", PortType::Palette)
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::palette("palette", "Palette", "gray-16"))
            .param(ParamSpec::int("start", "First index", 0, 0, 255))
            .param(ParamSpec::int("length", "Colors", 16, 1, 256))
            .param(ParamSpec::float("speed", "Speed", 4.0, -240.0, 240.0).describe("Steps per second."))
            .param(ParamSpec::float("offset", "Offset", 0.0, -256.0, 256.0).describe("Steps at time 0."))
            .param(ParamSpec::bool("smooth", "Blend between steps", false))
            .caps(Capabilities::POINTWISE.time_varying()),
        |cx, inputs, p| {
            let palette = common::palette(inputs, 0, p, "palette");
            let steps = p.f64("speed") * cx.time.to_f64() + p.f64("offset");
            let (start, length) = (p.usize("start"), p.usize("length"));
            let cycled = if p.bool("smooth") {
                dither_algo_palette::cycle_smooth(&palette, start, length, steps)
            } else {
                dither_algo_palette::cycle(&palette, start, length, steps.floor() as i64)
            };
            palette_out(cycled.map_err(failed)?)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("palette.remap", 1, "Map palette")
            .describe(
                "Keeps the indices of a dithered result and shows them in other colors, such as another Game Boy \
                 scheme. Indices past the new palette's end keep their colors.",
            )
            .input("indexed", "Result", PortType::Indexed)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("indexed", "Result", PortType::Indexed)
            .param(ParamSpec::palette("palette", "Palette", "gameboy"))
            .caps(Capabilities::POINTWISE.display_stage()),
        |_, inputs, p| {
            let (image, scale) = match inputs.first().and_then(Option::as_ref) {
                Some(Value::Indexed { image, scale }) => (image, *scale),
                Some(_) => return Err(NodeError::failed("input \"indexed\" has the wrong type")),
                None => return Err(NodeError::MissingInput("indexed".into())),
            };
            let palette = common::palette(inputs, 1, p, "palette");
            one(Value::Indexed {
                image: Arc::new(remap(image, &palette)),
                scale,
            })
        },
    ))?;

    let modes: Vec<(&str, &str)> = Mode::ALL.iter().map(|m| (m.name(), m.label())).collect();
    let dithers: Vec<&str> = Dither::ALL.iter().map(|d| d.name()).collect();
    r.register(FnNode::new(
        NodeMeta::new("palette.hardware", 1, "Retro hardware")
            .describe(
                "Quantizes under a machine's color rules: ZX Spectrum and C64 attribute cells, NES and Game Boy Color \
                 sub-palettes, Teletext mosaics. Sub-palettes are chosen for the whole image, then each cell is \
                 dithered with only its colors.",
            )
            .input("image", "Image", PortType::Image)
            .output("indexed", "Result", PortType::Indexed)
            .output("palette", "Palette", PortType::Palette)
            .param(ParamSpec::choice("mode", "Machine", Mode::default().name(), &modes))
            .param(ParamSpec::names("dither", "Dither", Dither::default().name(), &dithers))
            .param(
                ParamSpec::choice(
                    "space",
                    "Space",
                    "oklab",
                    &[
                        ("oklab", "Perceptual (OKLab)"),
                        ("srgb", "sRGB (gamma)"),
                        ("linear", "Linear light"),
                    ],
                )
                .describe("Where colors are compared and error spreads."),
            )
            .param(ParamSpec::float("strength", "Error strength", 1.0, 0.0, 1.0).when("dither", &[json!("diffusion")]))
            .param(ParamSpec::bool("serpentine", "Serpentine", true).when("dither", &[json!("diffusion")]))
            .param(ParamSpec::seed("seed", "Seed").when("mode", &[json!("nes"), json!("gbc")]))
            .param(scale_param())
            .param(matte_param())
            .caps(Capabilities::GLOBAL.seeded()),
        hardware_node,
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_sizes_keep_the_aspect() {
        assert_eq!(proxy_size(100, 50), (100, 50));
        assert_eq!(proxy_size(2048, 1024), (512, 256));
        assert_eq!(proxy_size(1000, 3), (512, 2));
        assert_eq!(proxy_size(3, 5000), (1, 512));
    }

    #[test]
    fn color_lists() {
        assert_eq!(color_list(" #000, #ffffff ,").unwrap(), [Rgb8::BLACK, Rgb8::WHITE]);
        assert!(color_list("").unwrap().is_empty());
        assert!(color_list("#zz").is_err());
    }
}
