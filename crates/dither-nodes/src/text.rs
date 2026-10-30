//! `text.*`: character art (§9.4). Atlases of glyphs, images matched to grids of characters, braille
//! and block mosaics, FIGlet lettering, text portraits and ANSI art import; and
//! `convert.chargrid_to_image`, which draws a grid with its atlas.

use std::sync::Arc;

use dither_algo_text::braille::{self, Dither};
use dither_algo_text::encode::ans;
use dither_algo_text::encode::ansi::{self, Encoding, ParseOptions};
use dither_algo_text::figlet::{self, FigFont};
use dither_algo_text::font::Font;
use dither_algo_text::portrait::{Modulate, PortraitOptions, portrait};
use dither_algo_text::sample::resample;
use dither_algo_text::{
    AnsiColors, AtlasOptions, CELL_KERNELS, CHARSETS, CellKernel, CharGrid, Charset, ColorMode, Depth, Error, Extra,
    Feedback, FlowKind, GlyphAtlas, GlyphSet, Layout, Matcher, Options, RenderOptions, Roles, Sampling, Search, build,
    convert, grid_size, render,
};
use dither_base::{Image, Plane};
use dither_color::{Palette, Rgb8, Space};
use dither_graph::doc::AssetKind;
use dither_graph::node::{input, optional};
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError, Value,
};
use serde_json::json;

use crate::common::{image_out, matte_param, one, space, space_param, working};

fn failed(e: Error) -> NodeError {
    match e {
        Error::Cancelled => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

fn grid_out(grid: CharGrid) -> Result<Vec<Value>, NodeError> {
    one(Value::CharGrid(Arc::new(grid)))
}

fn glyphs_input(inputs: &[Option<Value>], i: usize) -> Option<Arc<GlyphAtlas>> {
    optional(inputs, i, |v| match v {
        Value::Glyphs(g) => Some(g.clone()),
        _ => None,
    })
}

// ---------------------------------------------------------------------------------------------
// Shared parameters.

fn charset_params(default: &str) -> Vec<ParamSpec> {
    vec![
        ParamSpec::choice("charset", "Characters", default, CHARSETS).group("Glyphs"),
        ParamSpec::string("custom", "Custom characters", " .:-=+*#%@", false)
            .group("Glyphs")
            .when("charset", &[json!("custom")]),
    ]
}

/// A cell size that overrides the font's; 0 keeps the font's.
fn cell_params(width: i64, height: i64) -> Vec<ParamSpec> {
    vec![
        ParamSpec::int("cell_width", "Cell width", width, 0, 256)
            .group("Glyphs")
            .describe("Pixels; 0 takes the font's advance."),
        ParamSpec::int("cell_height", "Cell height", height, 0, 256)
            .group("Glyphs")
            .describe("Pixels; 0 takes the font's line height."),
    ]
}

fn charset(p: &Params) -> Charset {
    Charset::from_name(p.str("charset"), p.str("custom")).unwrap_or(Charset::Ascii)
}

fn cell_override(p: &Params) -> Option<(u32, u32)> {
    let (w, h) = (p.u32("cell_width"), p.u32("cell_height"));
    (w > 0 || h > 0).then_some((w, h))
}

/// The atlas options of a node's glyph parameters, filling a half-given cell from the font.
fn atlas_options(p: &Params, font: &Font, charset: Charset) -> AtlasOptions {
    let mut options = AtlasOptions {
        charset,
        size: p.f32("font_size"),
        tracking: p.i64("tracking") as i32,
        leading: p.i64("leading") as i32,
        cell: None,
        procedural: !p.get("procedural").is_boolean() || p.bool("procedural"),
    };
    if let Some((w, h)) = cell_override(p) {
        let natural = dither_algo_text::atlas::metrics(font, &options).cell;
        options.cell = Some((if w > 0 { w } else { natural.0 }, if h > 0 { h } else { natural.1 }));
    }
    options
}

fn font_size_param(default: f64) -> ParamSpec {
    ParamSpec::float("font_size", "Font size", default, 1.0, 256.0)
        .unit(dither_graph::param::Unit::Pixels)
        .group("Glyphs")
        .describe("The em in pixels for outline fonts; bitmap fonts take the nearest whole enlargement.")
}

/// The atlas on input `port`, or one built from the node's glyph parameters with the built-in font.
fn glyph_set(inputs: &[Option<Value>], port: usize, p: &Params) -> Result<GlyphSet, NodeError> {
    let atlas = match glyphs_input(inputs, port) {
        Some(a) => a,
        None => {
            let font = Font::builtin();
            Arc::new(build(Some(&font), &atlas_options(p, &font, charset(p))).map_err(failed)?)
        }
    };
    Ok(GlyphSet::new(atlas))
}

fn color_params(roles: &str) -> Vec<ParamSpec> {
    vec![
        ParamSpec::choice(
            "roles",
            "Colours",
            roles,
            &[
                ("mono", "Ink on paper"),
                ("foreground", "Ink colour per cell"),
                ("both", "Ink and background per cell"),
            ],
        )
        .group("Colour"),
        ParamSpec::choice(
            "depth",
            "Colour depth",
            "truecolor",
            &[
                ("truecolor", "24-bit"),
                ("ansi16", "ANSI 16"),
                ("xterm256", "xterm 256"),
                ("palette", "Palette"),
            ],
        )
        .group("Colour")
        .describe("A connected palette always applies."),
        ParamSpec::palette("palette", "Palette", "cga-16")
            .group("Colour")
            .when("depth", &[json!("palette")]),
        ParamSpec::color("ink", "Ink", Rgb8::WHITE).group("Colour"),
        ParamSpec::color("paper", "Paper", Rgb8::BLACK).group("Colour"),
        ansi_param().group("Colour"),
        space_param().group("Colour"),
    ]
}

fn ansi_param() -> ParamSpec {
    ParamSpec::choice(
        "ansi",
        "ANSI colours",
        "xterm",
        &[("xterm", "xterm"), ("vga", "VGA (ANSI art)")],
    )
    .describe("The RGB the 16 ANSI colours stand for.")
}

fn ansi_colors(p: &Params) -> AnsiColors {
    AnsiColors::from_name(p.str("ansi")).unwrap_or_default()
}

fn color_mode(inputs: &[Option<Value>], palette_port: usize, p: &Params) -> ColorMode {
    let roles = match p.str("roles") {
        "mono" => Roles::Mono,
        "foreground" => Roles::Foreground,
        _ => Roles::Both,
    };
    let connected: Option<Palette> = optional(inputs, palette_port, Value::as_palette).map(|p| (**p).clone());
    let depth = match (connected, p.str("depth")) {
        (Some(palette), _) => Depth::Palette(palette),
        (None, "ansi16") => Depth::Ansi16,
        (None, "xterm256") => Depth::Xterm256,
        (None, "palette") => Depth::Palette(p.palette("palette")),
        _ => Depth::Truecolor,
    };
    ColorMode {
        roles,
        depth,
        ink: p.color("ink"),
        paper: p.color("paper"),
        ansi: ansi_colors(p),
    }
}

fn layout_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::choice(
            "layout",
            "Grid by",
            "columns",
            &[
                ("columns", "Column count"),
                ("cell", "Cell size in pixels"),
                ("font", "Font size"),
            ],
        )
        .group("Grid")
        .describe("Font size: each cell covers as many pixels as a glyph has, so text is the font's size."),
        ParamSpec::int("columns", "Columns", 80, 1, 2000)
            .group("Grid")
            .when("layout", &[json!("columns")]),
        ParamSpec::int("cell_px_x", "Cell width", 8, 1, 512)
            .unit(dither_graph::param::Unit::Pixels)
            .group("Grid")
            .when("layout", &[json!("cell")]),
        ParamSpec::int("cell_px_y", "Cell height", 16, 1, 512)
            .unit(dither_graph::param::Unit::Pixels)
            .group("Grid")
            .when("layout", &[json!("cell")]),
    ]
}

fn layout(p: &Params) -> Layout {
    match p.str("layout") {
        "cell" => Layout::Cell(p.u32("cell_px_x"), p.u32("cell_px_y")),
        "font" => Layout::Atlas,
        _ => Layout::Columns(p.u32("columns")),
    }
}

fn feedback_params() -> Vec<ParamSpec> {
    let kernels: Vec<(&str, &str)> = CELL_KERNELS.iter().map(|k| (k.name, k.name)).collect();
    vec![
        ParamSpec::choice(
            "feedback",
            "Feedback",
            "none",
            &[
                ("none", "None"),
                ("diffuse", "Diffuse error over cells"),
                ("ordered", "Ordered (Bayer) offsets"),
            ],
        )
        .group("Feedback")
        .describe("Passes what each cell gets wrong to the next ones, as error diffusion does for pixels."),
        ParamSpec::choice("kernel", "Kernel", "floyd-steinberg", &kernels)
            .group("Feedback")
            .when("feedback", &[json!("diffuse")]),
        ParamSpec::bool("serpentine", "Serpentine", true)
            .group("Feedback")
            .when("feedback", &[json!("diffuse")]),
        ParamSpec::float("amount", "Amount", 1.0, 0.0, 1.0)
            .group("Feedback")
            .when("feedback", &[json!("diffuse"), json!("ordered")]),
        ParamSpec::names("ordered_size", "Matrix", "4", &["2", "4", "8"])
            .group("Feedback")
            .when("feedback", &[json!("ordered")]),
    ]
}

fn feedback(p: &Params) -> Feedback {
    let amount = p.f32("amount");
    match p.str("feedback") {
        "diffuse" => Feedback::Diffuse {
            kernel: CellKernel::by_name(p.str("kernel")).unwrap_or(&CELL_KERNELS[0]),
            serpentine: p.bool("serpentine"),
            amount,
        },
        "ordered" => Feedback::Ordered {
            size: p.str("ordered_size").parse().unwrap_or(4),
            amount: amount * 0.5,
        },
        _ => Feedback::None,
    }
}

fn sampling_param() -> ParamSpec {
    ParamSpec::choice(
        "sampling",
        "Compare at",
        "auto",
        &[
            ("auto", "Automatic"),
            ("2", "2×2 regions"),
            ("3", "3×3 regions"),
            ("4", "4×4 regions"),
            ("full", "Every pixel"),
        ],
    )
    .group("Matching")
    .describe("Automatic is exact for mosaics (2×3 for sextants) and up to 8×16 samples for fonts.")
}

fn sampling(p: &Params) -> Sampling {
    match p.str("sampling") {
        "2" => Sampling::Grid(2, 2),
        "3" => Sampling::Grid(3, 3),
        "4" => Sampling::Grid(4, 4),
        "full" => Sampling::Full,
        _ => Sampling::Auto,
    }
}

/// The image on input 0 flattened over the matte.
fn flat_image(cx: &EvalCx<'_>, inputs: &[Option<Value>], p: &Params) -> Result<Arc<Image>, NodeError> {
    working(cx, inputs, 0, 1, p.color("matte"))
}

/// The state `text.ascii` keeps for hysteresis: the grid of the frame before.
#[derive(Default)]
struct PreviousGrid(Option<Arc<CharGrid>>);

/// An atlas of every character `grid` uses, drawn with the built-in font and procedural shapes
/// at the grid's cell size: what draws a grid that came without its atlas.
fn atlas_for(grid: &CharGrid) -> Result<GlyphAtlas, NodeError> {
    let chars: String = {
        let mut seen = std::collections::BTreeSet::new();
        grid.cells
            .iter()
            .map(dither_algo_text::Cell::char)
            .filter(|c| seen.insert(*c))
            .collect()
    };
    let font = Font::builtin();
    let (w, h) = (grid.cell.0.max(1), grid.cell.1.max(1));
    let natural = font.metrics(0.0, 0, 0).cell;
    let options = AtlasOptions {
        charset: Charset::Custom(chars),
        // The largest whole enlargement of the 8×8 font that fits the cell.
        size: (w / natural.0).min(h / natural.1).max(1) as f32 * natural.1 as f32,
        cell: Some((w, h)),
        ..AtlasOptions::default()
    };
    build(Some(&font), &options).map_err(failed)
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_atlas(r)?;
    register_ascii(r)?;
    register_blocks(r)?;
    register_braille(r)?;
    register_figlet(r)?;
    register_portrait(r)?;
    register_import(r)?;
    register_render(r)?;
    Ok(())
}

fn register_atlas(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::asset("font", "Font", &[AssetKind::Font])
            .group("Glyphs")
            .describe("TTF, OTF, BDF or PSF. Without one, the built-in public-domain 8×8 font."),
    ];
    params.extend(charset_params("ascii"));
    params.push(font_size_param(16.0));
    params.push(ParamSpec::int("tracking", "Tracking", 0, -64, 64).group("Glyphs"));
    params.push(ParamSpec::int("leading", "Leading", 0, -64, 64).group("Glyphs"));
    params.extend(cell_params(0, 0));
    params.push(
        ParamSpec::bool("procedural", "Exact blocks", true)
            .group("Glyphs")
            .describe("Draw blocks, mosaics, shades, braille and box drawing exactly rather than from the font."),
    );
    r.register(FnNode::new(
        NodeMeta::new("text.atlas", 1, "Glyph atlas")
            .describe("The characters of a set drawn once from a font at a cell size, for matching and display.")
            .output("glyphs", "Glyphs", PortType::Glyphs)
            .params(params)
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let font = match p.asset("font") {
                Some(id) => Font::parse_shared(cx.assets.bytes(id).map_err(NodeError::Failed)?).map_err(failed)?,
                None => Font::builtin(),
            };
            cx.check()?;
            let atlas = build(Some(&font), &atlas_options(p, &font, charset(p))).map_err(failed)?;
            one(Value::Glyphs(Arc::new(atlas)))
        },
    ))
}

fn register_ascii(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::choice(
            "matcher",
            "Match by",
            "structure",
            &[
                ("luminance", "Brightness"),
                ("structure", "Shape"),
                ("edges", "Edges and brightness"),
                ("fit", "Shape and colours together"),
            ],
        )
        .group("Matching"),
        ParamSpec::choice(
            "search",
            "Search",
            "auto",
            &[
                ("auto", "Automatic"),
                ("exact", "Exact"),
                ("approximate", "Approximate"),
            ],
        )
        .group("Matching")
        .when("matcher", &[json!("structure")])
        .describe("Approximate indexes large alphabets (thousands of CJK characters) by principal components."),
        ParamSpec::float("edge_threshold", "Edge strength", 0.25, 0.0, 1.0)
            .group("Matching")
            .when("matcher", &[json!("edges")]),
        ParamSpec::choice(
            "flow_kind",
            "Flow input is",
            "tangent",
            &[
                ("tangent", "Along edges (tangent flow)"),
                ("gradient", "Across edges (gradient)"),
            ],
        )
        .group("Matching")
        .when("matcher", &[json!("edges")]),
        sampling_param(),
        ParamSpec::float("hysteresis", "Hold characters", 0.0, 0.0, 2.0)
            .group("Matching")
            .describe(
                "In video, keep the previous frame's character while its error is within this share of the best, \
                 to stop flicker.",
            ),
    ];
    params.extend(color_params("foreground"));
    params.extend(layout_params());
    params.extend(feedback_params());
    params.extend(charset_params("ascii"));
    params.push(font_size_param(8.0));
    params.extend(cell_params(0, 0));
    params.push(matte_param());
    r.register(FnNode::new(
        NodeMeta::new("text.ascii", 1, "ASCII art")
            .describe(
                "Matches each cell of the image to a character by brightness, shape, edges or a joint fit of \
                 shape and colours; glyphs from a connected atlas or the built-in font.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("glyphs", "Glyphs", PortType::Glyphs)
            .optional_input("palette", "Palette", PortType::Palette)
            .optional_input("flow", "Flow field", PortType::Image)
            .output("grid", "Characters", PortType::CharGrid)
            .params(params)
            // Without a frame before (after a seek), hysteresis just starts again: nothing to replay.
            .caps(Capabilities::GLOBAL.stateful(0)),
        |cx, inputs, p| {
            let image = flat_image(cx, inputs, p)?;
            let set = glyph_set(inputs, 1, p)?;
            cx.check()?;
            let matcher = match p.str("matcher") {
                "luminance" => Matcher::Luminance,
                "edges" => Matcher::Edges {
                    threshold: p.f32("edge_threshold"),
                    flow: if p.str("flow_kind") == "gradient" {
                        FlowKind::Gradient
                    } else {
                        FlowKind::Tangent
                    },
                },
                "fit" => Matcher::Fit,
                _ => Matcher::Structure {
                    search: match p.str("search") {
                        "exact" => Search::Exact,
                        "approximate" => Search::Approximate { checks: 32 },
                        _ => Search::Auto,
                    },
                },
            };
            let options = Options {
                matcher,
                color: color_mode(inputs, 2, p),
                space: space(p),
                layout: layout(p),
                sampling: sampling(p),
                feedback: feedback(p),
                hysteresis: p.f32("hysteresis"),
            };
            let flow = optional(inputs, 3, Value::as_image);
            let hold = options.hysteresis > 0.0;
            let previous = if hold {
                cx.state::<PreviousGrid>().0.clone()
            } else {
                None
            };
            let extra = Extra {
                flow: flow.map(|f| &**f),
                previous: previous.as_deref(),
            };
            let grid = Arc::new(convert(&image, &set, &options, extra, cx.cancel).map_err(failed)?);
            if hold {
                cx.state::<PreviousGrid>().0 = Some(grid.clone());
            }
            one(Value::CharGrid(grid))
        },
    ))
}

fn register_blocks(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::choice(
            "blocks",
            "Blocks",
            "sextants",
            &[
                ("half", "Half blocks (1×2)"),
                ("quadrants", "Quadrants (2×2)"),
                ("sextants", "Sextants (2×3)"),
                ("octants", "Octants (2×4)"),
                ("teletext", "Teletext (2×3, separated too)"),
            ],
        )
        .group("Glyphs")
        .describe("Octants need a font with Unicode 16's Symbols for Legacy Computing Supplement to show."),
    ];
    params.extend(cell_params(8, 16));
    params.extend(color_params("both"));
    params.extend(layout_params());
    params.extend(feedback_params());
    params.push(matte_param());
    r.register(FnNode::new(
        NodeMeta::new("text.blocks", 1, "Block mosaic")
            .describe(
                "Half blocks, quadrants, sextants or octants with an ink and a background colour per cell, \
                 fitted by least squares: twice to four times the resolution of plain characters.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("grid", "Characters", PortType::CharGrid)
            .params(params)
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = flat_image(cx, inputs, p)?;
            let charset = match p.str("blocks") {
                "half" => Charset::Half,
                "quadrants" => Charset::Quadrants,
                "octants" => Charset::Octants,
                "teletext" => Charset::Teletext,
                _ => Charset::Sextants,
            };
            let cell = (p.u32("cell_width").max(1), p.u32("cell_height").max(1));
            let options = AtlasOptions {
                charset,
                cell: Some(cell),
                ..AtlasOptions::default()
            };
            let set = GlyphSet::new(Arc::new(build(None, &options).map_err(failed)?));
            cx.check()?;
            let options = Options {
                matcher: Matcher::Fit,
                color: color_mode(inputs, 1, p),
                space: space(p),
                layout: layout(p),
                sampling: Sampling::Auto,
                feedback: feedback(p),
                hysteresis: 0.0,
            };
            grid_out(convert(&image, &set, &options, Extra::default(), cx.cancel).map_err(failed)?)
        },
    ))
}

fn register_braille(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::choice(
            "dither",
            "Dither",
            "floyd-steinberg",
            &[
                ("floyd-steinberg", "Floyd–Steinberg"),
                ("atkinson", "Atkinson"),
                ("threshold", "Threshold"),
            ],
        )
        .describe("How tones become dots: each cell holds 2×4 of them."),
        ParamSpec::float("threshold", "Threshold", 0.5, 0.0, 1.0).when("dither", &[json!("threshold")]),
        ParamSpec::bool("invert", "Dots for dark", false)
            .describe("Raise dots where the image is dark, for light paper."),
        ParamSpec::choice(
            "roles",
            "Colours",
            "mono",
            &[("mono", "Ink on paper"), ("foreground", "Ink colour per cell")],
        )
        .group("Colour"),
        ParamSpec::color("ink", "Ink", Rgb8::WHITE).group("Colour"),
        ParamSpec::color("paper", "Paper", Rgb8::BLACK).group("Colour"),
        space_param().group("Colour"),
    ];
    params.extend(cell_params(8, 16));
    params.extend(layout_params());
    params.push(matte_param());
    r.register(FnNode::new(
        NodeMeta::new("text.braille", 1, "Braille")
            .describe("Dithers the image to one bit at 2×4 dots a cell and packs the dots into braille patterns.")
            .input("image", "Image", PortType::Image)
            .output("grid", "Characters", PortType::CharGrid)
            .params(params)
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = flat_image(cx, inputs, p)?;
            let cell = (p.u32("cell_width").max(1), p.u32("cell_height").max(1));
            let atlas = build(
                None,
                &AtlasOptions {
                    charset: Charset::Braille,
                    cell: Some(cell),
                    ..AtlasOptions::default()
                },
            )
            .map_err(failed)?;
            let (cols, rows) = grid_size((image.width(), image.height()), cell, layout(p));
            let space: Space = space(p);
            let planes: Vec<Plane<f32>> = image
                .color_planes()
                .iter()
                .map(|pl| resample(pl, cols * 2, rows * 4))
                .collect();
            let tones = crate::common::tones(&planes, space);
            let method = match p.str("dither") {
                "atkinson" => Dither::Atkinson,
                "threshold" => Dither::Threshold(p.f32("threshold")),
                _ => Dither::FloydSteinberg,
            };
            let bits = braille::dither(&tones, method, p.bool("invert"), cx.cancel).map_err(failed)?;
            let mut grid = braille::pack(&bits, p.color("ink"), p.color("paper"), cell, atlas.id);
            if p.str("roles") == "foreground" {
                let colours: Vec<Plane<f32>> = image.color_planes().iter().map(|pl| resample(pl, cols, rows)).collect();
                for (i, c) in grid.cells.iter_mut().enumerate() {
                    let (x, y) = (i as u32 % cols, i as u32 / cols);
                    let rgb = match colours.as_slice() {
                        [g] => [g.get(x, y); 3],
                        pl => [pl[0].get(x, y), pl[1].get(x, y), pl[2].get(x, y)],
                    };
                    c.fg = dither_algo_text::color::rgb_u32(Rgb8::from_linear(rgb));
                }
            }
            grid_out(grid)
        },
    ))
}

fn register_figlet(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::asset("font", "FIGlet font", &[AssetKind::Font, AssetKind::Blob])
            .describe("A .flf font. Without one, big letters from the built-in 8×8 font."),
        ParamSpec::string("text", "Text", "Dither", true),
        ParamSpec::choice(
            "fit",
            "Letters",
            "font",
            &[
                ("font", "As the font says"),
                ("full", "Full width"),
                ("kerning", "Touching"),
                ("smushing", "Merged"),
            ],
        ),
        ParamSpec::choice(
            "style",
            "Built-in letters",
            "half",
            &[("half", "Half blocks ▀▄"), ("full", "Full blocks █")],
        )
        .when("font", &[serde_json::Value::Null]),
        ParamSpec::color("ink", "Ink", Rgb8::WHITE).group("Colour"),
        ParamSpec::color("paper", "Paper", Rgb8::BLACK).group("Colour"),
    ];
    params.extend(cell_params(8, 16));
    r.register(FnNode::new(
        NodeMeta::new("text.figlet", 1, "FIGlet lettering")
            .describe("Big lettering made of characters, from a FIGlet font.")
            .output("grid", "Characters", PortType::CharGrid)
            .params(params)
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let font = match p.asset("font") {
                Some(id) => {
                    let bytes = cx.assets.bytes(id).map_err(NodeError::Failed)?;
                    FigFont::parse(&String::from_utf8_lossy(&bytes)).map_err(failed)?
                }
                None => {
                    let Font::Bitmap(builtin) = Font::builtin() else {
                        return Err(NodeError::failed("the built-in font is a bitmap font"));
                    };
                    FigFont::from_bitmap(&builtin, if p.str("style") == "full" { 1 } else { 2 })
                }
            };
            let fit = match p.str("fit") {
                "full" => figlet::Fit::Full,
                "kerning" => figlet::Fit::Kerning,
                "smushing" => figlet::Fit::Smushing,
                _ => font.default_fit(),
            };
            let lines = font.render(p.str("text"), fit);
            let mut grid = ansi::from_text(&lines.join("\n"), p.color("ink"), p.color("paper"));
            grid.cell = (p.u32("cell_width").max(1), p.u32("cell_height").max(1));
            grid_out(grid)
        },
    ))
}

fn register_portrait(r: &mut Registry) -> Result<(), RegistryError> {
    let mut params = vec![
        ParamSpec::string("text", "Text", "DITHER EVERY THING ", true),
        ParamSpec::choice(
            "modulate",
            "Picture through",
            "color",
            &[
                ("color", "Colour of the text"),
                ("brightness", "Brightness of the ink"),
                ("weight", "Weight (bold where light)"),
            ],
        ),
        ParamSpec::bool("skip_spaces", "Run on", true).describe("Leave out spaces so the text fills every cell."),
        ParamSpec::float("fade", "Fade dark areas", 0.0, 0.0, 1.0),
        ParamSpec::color("ink", "Ink", Rgb8::WHITE).group("Colour"),
        ParamSpec::color("paper", "Paper", Rgb8::BLACK).group("Colour"),
    ];
    params.extend(cell_params(8, 16));
    params.extend(layout_params());
    params.push(matte_param());
    r.register(FnNode::new(
        NodeMeta::new("text.portrait", 1, "Text portrait")
            .describe("Fills the grid with a text in reading order, the picture showing through its colour or weight.")
            .input("image", "Image", PortType::Image)
            .optional_input("glyphs", "Glyphs", PortType::Glyphs)
            .output("grid", "Characters", PortType::CharGrid)
            .params(params)
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = flat_image(cx, inputs, p)?;
            let (cell, atlas) = match glyphs_input(inputs, 1) {
                Some(a) => (a.cell, a.id),
                None => ((p.u32("cell_width").max(1), p.u32("cell_height").max(1)), 0),
            };
            let options = PortraitOptions {
                text: p.str("text").into(),
                layout: layout(p),
                modulate: match p.str("modulate") {
                    "brightness" => Modulate::Brightness,
                    "weight" => Modulate::Weight,
                    _ => Modulate::Color,
                },
                ink: p.color("ink"),
                background: p.color("paper"),
                skip_spaces: p.bool("skip_spaces"),
                fade: p.f32("fade"),
            };
            grid_out(portrait(&image, cell, atlas, &options))
        },
    ))
}

fn register_import(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("text.import_ansi", 1, "ANSI art")
            .describe("An .ans file (code page 437 and SAUCE) or terminal text with escape codes, as characters.")
            .output("grid", "Characters", PortType::CharGrid)
            .param(ParamSpec::asset("asset", "File", &[AssetKind::Blob]))
            .param(
                ParamSpec::choice(
                    "format",
                    "Format",
                    "auto",
                    &[
                        ("auto", "Automatic"),
                        ("ans", "ANSI art (code page 437)"),
                        ("utf8", "Terminal text (UTF-8)"),
                    ],
                )
                .describe("Automatic reads files with a SAUCE record, or that are not UTF-8, as ANSI art."),
            )
            .param(
                ParamSpec::int("width", "Columns", 0, 0, 4096).describe("0 takes SAUCE's width, else 80 for ANSI art."),
            )
            .param(ParamSpec::choice(
                "ice",
                "Blink means",
                "auto",
                &[
                    ("auto", "As SAUCE says"),
                    ("bright", "Bright background (iCE)"),
                    ("blink", "Blink"),
                ],
            ))
            .param(ParamSpec::int("cell_width", "Cell width", 8, 1, 256))
            .param(ParamSpec::int("cell_height", "Cell height", 16, 1, 256))
            .caps(Capabilities::GLOBAL),
        |cx, _, p| {
            let id = p.asset("asset").ok_or_else(|| NodeError::failed("no file chosen"))?;
            let bytes = cx.assets.bytes(id).map_err(NodeError::Failed)?;
            let sauce = ans::Sauce::read(&bytes);
            let art = match p.str("format") {
                "ans" => true,
                "utf8" => false,
                _ => sauce.is_some() || std::str::from_utf8(&bytes).is_err(),
            };
            let width = p.u32("width");
            let mut grid = if art {
                let (mut grid, _) = ans::read(&bytes);
                let override_ice = match p.str("ice") {
                    "bright" => Some(true),
                    "blink" => Some(false),
                    _ => None,
                };
                if width > 0 || override_ice.is_some() {
                    let end = sauce.as_ref().map_or(bytes.len(), |(_, end)| *end);
                    let options = ParseOptions {
                        encoding: Encoding::Cp437,
                        width: Some(if width > 0 {
                            width
                        } else {
                            sauce.as_ref().map_or(80, |(s, _)| u32::from(s.width).max(1))
                        }),
                        ice: override_ice.unwrap_or_else(|| sauce.as_ref().is_some_and(|(s, _)| s.ice)),
                        colors: AnsiColors::Vga,
                        ..ParseOptions::default()
                    };
                    grid = ansi::parse(&bytes[..end], &options);
                }
                grid
            } else {
                let options = ParseOptions {
                    width: (width > 0).then_some(width),
                    ice: p.str("ice") == "bright",
                    ..ParseOptions::default()
                };
                ansi::parse(&bytes, &options)
            };
            grid.cell = (p.u32("cell_width").max(1), p.u32("cell_height").max(1));
            grid_out(grid)
        },
    ))
}

fn register_render(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("convert.chargrid_to_image", 1, "Characters to image")
            .describe("Draws a grid of characters with its glyph atlas, as the display and raster exports do.")
            .input("grid", "Characters", PortType::CharGrid)
            .optional_input("glyphs", "Glyphs", PortType::Glyphs)
            .output("image", "Image", PortType::Image)
            .param(ansi_param())
            .param(
                ParamSpec::palette("palette", "Indexed colours", "cga-16")
                    .describe("What palette indices stand for when the grid was matched to a custom palette."),
            )
            .param(ParamSpec::bool("use_palette", "Indices are palette colours", false))
            .param(
                ParamSpec::choice(
                    "blend",
                    "Antialiasing in",
                    "srgb",
                    &[("srgb", "sRGB, as terminals"), ("linear", "Linear light")],
                )
                .describe("Where ink and paper mix at the edges of glyphs."),
            )
            .param(
                ParamSpec::choice(
                    "size",
                    "Size",
                    "composition",
                    &[("composition", "Composition size"), ("glyphs", "Glyph pixels")],
                )
                .describe("Glyph pixels gives each atlas pixel one image pixel (times the scale)."),
            )
            .param(ParamSpec::int("scale", "Scale", 1, 1, 16).when("size", &[json!("glyphs")]))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let grid = input(inputs, 0, "grid", |v| match v {
                Value::CharGrid(g) => Some(g.clone()),
                _ => None,
            })?;
            let atlas = match glyphs_input(inputs, 1) {
                Some(a) => a,
                None => Arc::new(atlas_for(&grid)?),
            };
            cx.check()?;
            let options = RenderOptions {
                space: if p.str("blend") == "linear" {
                    Space::Linear
                } else {
                    Space::Srgb
                },
                ansi: ansi_colors(p),
                palette: p.bool("use_palette").then(|| p.palette("palette")),
                scale: if p.str("size") == "glyphs" {
                    p.u32("scale").max(1)
                } else {
                    1
                },
            };
            let drawn = render(&grid, &atlas, &options);
            let (w, h) = cx.comp_size;
            if p.str("size") == "glyphs" || (w, h) == (drawn.width(), drawn.height()) || w == 0 || h == 0 {
                return image_out(drawn);
            }
            let planes = drawn.planes().iter().map(|pl| resample(pl, w, h)).collect();
            image_out(Image::new(drawn.layout(), drawn.transfer(), planes).map_err(NodeError::failed)?)
        },
    ))
}
