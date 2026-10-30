//! `print.*`: halftone screens, CMYK and spot separation, overprint previews, press-ready plates,
//! dot gain and physical mosaics. Coverage travels as `Mask`s (1 is solid ink); plates come out as
//! two-colour `Indexed` results with index 1 for ink.

use std::sync::Arc;

use dither_algo_print::{
    BUILTIN_MOSAICS, BlackGeneration, Bom, ChartOptions, Curve, DotGain, DotRange, DotShape, Grain, InkSet, Layer,
    MAX_INKS, Marks, MosaicOptions, MosaicPalette, PROCESS_INKS, RangeMode, Screen, ScreenSpec, Separation, SpotLut,
    area_average, chart, film, grid_size, overprint, quantize, with_marks,
};
use dither_base::{Image, Plane};
use dither_color::{Indexed, Palette, Rgb8};
use dither_graph::node::{input, optional};
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Registry, RegistryError, Value,
};
use serde_json::json;

use crate::common::{flatten, image, image_of, image_out, one};

fn failed(e: dither_algo_print::Error) -> NodeError {
    match e {
        dither_algo_print::Error::Cancelled(_) => NodeError::Cancelled,
        other => NodeError::failed(other),
    }
}

fn mask(plane: Plane<f32>) -> Value {
    Value::Mask(Arc::new(plane))
}

/// Linear-light RGB planes as an image.
fn rgb_image(planes: [Plane<f32>; 3]) -> Result<Image, NodeError> {
    image_of(planes.into(), None)
}

/// A plate as a two-colour result: index 0 paper, 1 ink.
fn plate_value(plate: Plane<u8>, paper: Rgb8, ink: Rgb8) -> Result<Value, NodeError> {
    let palette = Palette::new(vec![paper, ink]).map_err(NodeError::failed)?;
    Ok(Value::Indexed {
        image: Arc::new(Indexed::new(plate, palette)),
        scale: 1,
    })
}

/// Ink coverage of an image: one minus its luminance in linear light, so the screened plate's
/// average reflectance matches the image; transparent pixels are paper.
fn coverage_of(image: &Image) -> Plane<f32> {
    let lum = match image.color_planes() {
        [gray] => gray.clone(),
        [r, g, b] => Plane::from_fn(image.width(), image.height(), |x, y| {
            dither_color::luminance([r.get(x, y), g.get(x, y), b.get(x, y)])
        }),
        _ => unreachable!("images have one or three color planes"),
    };
    Plane::from_fn(image.width(), image.height(), |x, y| {
        let c = (1.0 - lum.get(x, y)).clamp(0.0, 1.0);
        image.alpha().map_or(c, |a| c * a.get(x, y).clamp(0.0, 1.0))
    })
}

/// The color planes of an image flattened over white, as three planes.
fn rgb_of(image: &Image) -> [Plane<f32>; 3] {
    let flat = flatten(image, Rgb8::WHITE, image.width(), image.height());
    match &*flat {
        [gray] => [gray.clone(), gray.clone(), gray.clone()],
        [r, g, b] => [r.clone(), g.clone(), b.clone()],
        _ => unreachable!("images have one or three color planes"),
    }
}

fn shape_param() -> ParamSpec {
    let names: Vec<(&str, &str)> = DotShape::ALL
        .iter()
        .map(|s| {
            (
                s.name(),
                match s {
                    DotShape::Round => "Round",
                    DotShape::Elliptical => "Elliptical",
                    DotShape::Square => "Square",
                    DotShape::Diamond => "Diamond",
                    DotShape::Line => "Line",
                    DotShape::Cross => "Cross",
                    DotShape::Euclidean => "Euclidean",
                },
            )
        })
        .collect();
    ParamSpec::choice("shape", "Dot shape", "round", &names).group("Screen")
}

/// The parameters of a screen, with `angle` defaulting to `angle`.
fn screen_params(angle: f64) -> Vec<ParamSpec> {
    let am = [json!("am")];
    let fm = [json!("fm")];
    vec![
        ParamSpec::choice(
            "screen",
            "Screen",
            "am",
            &[("am", "AM dots (lines per inch)"), ("fm", "FM stochastic")],
        )
        .group("Screen"),
        ParamSpec::float("dpi", "Device resolution", 600.0, 36.0, 4800.0)
            .describe("Pixels per inch of the output device: one composition pixel is one device pixel.")
            .group("Screen"),
        ParamSpec::float("lpi", "Ruling", 60.0, 2.0, 600.0)
            .unit(Unit::Lpi)
            .describe("Dot rows per inch. Cells under 2 pixels are refused.")
            .group("Screen")
            .when("screen", &am),
        ParamSpec::float("angle", "Angle", angle, -180.0, 180.0)
            .unit(Unit::Degrees)
            .describe("Counter-clockwise from horizontal; reached exactly by a rational-tangent supercell.")
            .group("Screen")
            .when("screen", &am),
        shape_param().when("screen", &am),
        ParamSpec::int("fm_size", "Noise tile", 64, 16, 128)
            .group("Screen")
            .when("screen", &fm),
        ParamSpec::int("fm_dot", "FM dot size", 1, 1, 8)
            .describe("The smallest printed dot, in pixels across.")
            .group("Screen")
            .when("screen", &fm),
        ParamSpec::seed("seed", "Seed").group("Screen").when("screen", &fm),
    ]
}

fn screen_of(cx: &EvalCx<'_>, p: &Params) -> Result<Screen, NodeError> {
    if p.str("screen") == "fm" {
        let seed = cx.seed_for(p.seed("seed"), false);
        return Screen::fm(p.u32("fm_size"), seed, p.u32("fm_dot")).map_err(failed);
    }
    Screen::am(&ScreenSpec {
        lpi: p.f64("lpi"),
        dpi: p.f64("dpi"),
        angle: p.f64("angle"),
        shape: DotShape::from_name(p.str("shape")).unwrap_or_default(),
        max_tile: 1024,
    })
    .map_err(failed)
}

/// Default ink colours: blue, fluorescent pink, yellow and black, a common four-drum set.
const INK_DEFAULTS: [Rgb8; MAX_INKS] = [
    Rgb8::new(0x00, 0x78, 0xbf),
    Rgb8::new(0xff, 0x48, 0xb0),
    Rgb8::new(0xff, 0xe8, 0x00),
    Rgb8::new(0x00, 0x00, 0x00),
];

fn ink_params() -> Vec<ParamSpec> {
    let mut specs: Vec<ParamSpec> = (0..MAX_INKS)
        .map(|i| {
            ParamSpec::color(&format!("ink{}", i + 1), &format!("Ink {}", i + 1), INK_DEFAULTS[i])
                .describe("The ink printed solid on this paper, as a swatch shows it.")
                .group("Inks")
        })
        .collect();
    specs.push(ParamSpec::color("paper", "Paper", Rgb8::WHITE).group("Inks"));
    specs
}

/// Ink colours from the palette port if connected, else `count` ink parameters.
fn inks_of(inputs: &[Option<Value>], port: usize, p: &Params, count: usize) -> Vec<Rgb8> {
    match optional(inputs, port, Value::as_palette) {
        Some(palette) => palette.colors().iter().take(MAX_INKS).copied().collect(),
        None => (0..count.clamp(1, MAX_INKS))
            .map(|i| p.color(&format!("ink{}", i + 1)))
            .collect(),
    }
}

fn ink_set(paper: Rgb8, inks: &[Rgb8]) -> Result<InkSet, NodeError> {
    let inks: Vec<[f32; 3]> = inks.iter().map(|c| c.linear()).collect();
    InkSet::new(paper.linear(), &inks).map_err(failed)
}

fn register_screen(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("print.screen", 1, "Halftone screen")
            .describe(
                "Screens an image or a coverage mask with AM dots at an exact ruling and angle, or an FM \
                 stochastic screen. Also outputs the screen as a threshold map for ordered dithering.",
            )
            .optional_input("image", "Image", PortType::Image)
            .optional_input("mask", "Coverage", PortType::Mask)
            .output("indexed", "Plate", PortType::Indexed)
            .output("map", "Threshold map", PortType::ThresholdMap)
            .params(screen_params(45.0))
            .param(ParamSpec::color("paper_color", "Paper", Rgb8::WHITE))
            .param(ParamSpec::color("ink_color", "Ink", Rgb8::BLACK))
            .caps(Capabilities::POINTWISE.seeded()),
        |cx, inputs, p| {
            let coverage = match (
                optional(inputs, 1, Value::as_mask),
                optional(inputs, 0, Value::as_image),
            ) {
                (Some(m), _) => (**m).clone(),
                (None, Some(image)) => coverage_of(image),
                (None, None) => return Err(NodeError::MissingInput("image".into())),
            };
            let screen = screen_of(cx, p)?;
            cx.check()?;
            let plate = screen.screen(&coverage, [0, 0], cx.cancel)?;
            Ok(vec![
                plate_value(plate, p.color("paper_color"), p.color("ink_color"))?,
                Value::ThresholdMap(Arc::new(screen.threshold_map())),
            ])
        },
    ))
}

fn register_cmyk(r: &mut Registry) -> Result<(), RegistryError> {
    let process = ["cyan", "magenta", "yellow", "black"];
    let mut meta = NodeMeta::new("print.cmyk", 1, "CMYK separation")
        .describe(
            "Separates an image into cyan, magenta, yellow and black coverage by grey component \
             replacement or under colour removal, under a total ink limit. No ICC profiles: the model \
             is ideal inks multiplying over paper, which the preview shows.",
        )
        .input("image", "Image", PortType::Image)
        .output("c", "Cyan", PortType::Mask)
        .output("m", "Magenta", PortType::Mask)
        .output("y", "Yellow", PortType::Mask)
        .output("k", "Black", PortType::Mask)
        .output("preview", "Preview", PortType::Image)
        .param(ParamSpec::choice(
            "black",
            "Black generation",
            "gcr",
            &[("gcr", "GCR (all colours)"), ("ucr", "UCR (neutrals only)")],
        ))
        .param(
            ParamSpec::float("amount", "Black amount", 80.0, 0.0, 100.0)
                .unit(Unit::Percent)
                .describe("How much of the grey component black takes."),
        )
        .param(
            ParamSpec::float("start", "Black start", 20.0, 0.0, 99.0)
                .unit(Unit::Percent)
                .describe("Black begins where the grey component passes this."),
        )
        .param(
            ParamSpec::float("ink_limit", "Total ink limit", 300.0, 100.0, 400.0)
                .unit(Unit::Percent)
                .describe("The most ink any pixel carries, all four plates together."),
        );
    for (i, name) in process.iter().enumerate() {
        let label = format!("{}{} ink", name[..1].to_uppercase(), &name[1..]);
        meta = meta.param(
            ParamSpec::color(&format!("{name}_ink"), &label, Rgb8::from_linear(PROCESS_INKS[i])).group("Preview"),
        );
    }
    let meta = meta
        .param(ParamSpec::color("paper", "Paper", Rgb8::WHITE).group("Preview"))
        .caps(Capabilities::POINTWISE);
    r.register(FnNode::new(meta, move |cx, inputs, p| {
        let image = image(inputs, 0, "image")?;
        let rgb = rgb_of(image);
        let separation = Separation {
            black: BlackGeneration::from_name(p.str("black")).unwrap_or_default(),
            amount: p.f32("amount") / 100.0,
            start: p.f32("start") / 100.0,
            ink_limit: p.f32("ink_limit") / 100.0,
        };
        let plates = separation.separate_planes([&rgb[0], &rgb[1], &rgb[2]], cx.cancel)?;
        let inks: Vec<Rgb8> = process.iter().map(|name| p.color(&format!("{name}_ink"))).collect();
        let set = ink_set(p.color("paper"), &inks)?;
        let layers: Vec<Layer<'_>> = plates
            .iter()
            .map(|coverage| Layer {
                coverage,
                offset: [0.0, 0.0],
            })
            .collect();
        let size = (image.width(), image.height());
        let preview = overprint(&set, &layers, size, Grain::default(), cx.cancel).map_err(failed)?;
        let [c, m, y, k] = plates;
        Ok(vec![
            mask(c),
            mask(m),
            mask(y),
            mask(k),
            Value::Image(Arc::new(rgb_image(preview)?)),
        ])
    }))
}

fn register_spot(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("print.spot", 1, "Spot / Riso separation")
            .describe(
                "Separates an image into 2 to 4 spot inks (Riso drums, screen-print colours): the coverage of \
                 each ink that best mixes each colour when the inks overprint, solved on a 3D lookup table. \
                 A connected palette gives the inks (its first four colours).",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Inks", PortType::Palette)
            .output("plate1", "Plate 1", PortType::Mask)
            .output("plate2", "Plate 2", PortType::Mask)
            .output("plate3", "Plate 3", PortType::Mask)
            .output("plate4", "Plate 4", PortType::Mask)
            .output("preview", "Preview", PortType::Image)
            .param(ParamSpec::int("inks", "Inks", 2, 1, MAX_INKS as i64).describe("Without a palette input."))
            .params(ink_params())
            .param(
                ParamSpec::int("lut_size", "Table size", 33, 5, 65)
                    .fixed()
                    .describe("Grid points per axis of the solved table; 33 is plenty, smaller is faster."),
            )
            .caps(Capabilities::POINTWISE),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let inks = inks_of(inputs, 1, p, p.usize("inks"));
            let set = ink_set(p.color("paper"), &inks)?;
            let lut = SpotLut::cached(&set, p.u32("lut_size"), cx.cancel)?;
            let rgb = rgb_of(image);
            let plates = lut.separate([&rgb[0], &rgb[1], &rgb[2]], cx.cancel)?;
            let layers: Vec<Layer<'_>> = plates
                .iter()
                .map(|coverage| Layer {
                    coverage,
                    offset: [0.0, 0.0],
                })
                .collect();
            let size = (image.width(), image.height());
            let preview = overprint(&set, &layers, size, Grain::default(), cx.cancel).map_err(failed)?;
            let mut out: Vec<Value> = plates.into_iter().map(mask).collect();
            out.resize_with(MAX_INKS, || mask(Plane::new(size.0, size.1, 0.0)));
            out.push(Value::Image(Arc::new(rgb_image(preview)?)));
            Ok(out)
        },
    ))
}

fn register_overprint(r: &mut Registry) -> Result<(), RegistryError> {
    let mut meta = NodeMeta::new("print.overprint", 1, "Overprint preview")
        .describe(
            "Shows how plates print together: each ink multiplies over the paper, shifted by its \
             misregistration and thinned by seeded ink grain. Plate n prints in ink n.",
        )
        .optional_input("plate1", "Plate 1", PortType::Mask)
        .optional_input("plate2", "Plate 2", PortType::Mask)
        .optional_input("plate3", "Plate 3", PortType::Mask)
        .optional_input("plate4", "Plate 4", PortType::Mask)
        .optional_input("palette", "Inks", PortType::Palette)
        .output("image", "Preview", PortType::Image)
        .params(ink_params());
    for i in 1..=MAX_INKS {
        meta = meta.param(
            ParamSpec::vec2(
                &format!("offset{i}"),
                &format!("Plate {i} offset"),
                [0.0, 0.0],
                -64.0,
                64.0,
            )
            .unit(Unit::Pixels)
            .group("Registration"),
        );
    }
    let meta = meta
        .param(
            ParamSpec::float("grain", "Ink grain", 0.0, 0.0, 100.0)
                .unit(Unit::Percent)
                .describe("How much coverage the thinnest spots of ink lose.")
                .group("Grain"),
        )
        .param(
            ParamSpec::float("grain_scale", "Grain size", 2.0, 0.5, 64.0)
                .unit(Unit::Pixels)
                .group("Grain"),
        )
        .param(ParamSpec::seed("seed", "Seed").group("Grain"))
        .caps(Capabilities::neighborhood(64).seeded());
    r.register(FnNode::new(meta, |cx, inputs, p| {
        let palette = optional(inputs, MAX_INKS, Value::as_palette);
        let mut plates: Vec<(Arc<Plane<f32>>, Rgb8, [f32; 2])> = Vec::new();
        for i in 0..MAX_INKS {
            let Some(plate) = optional(inputs, i, Value::as_mask) else {
                continue;
            };
            let ink = match palette {
                Some(palette) => *palette.colors().get(i).unwrap_or(&Rgb8::BLACK),
                None => p.color(&format!("ink{}", i + 1)),
            };
            let [dx, dy] = p.vec2(&format!("offset{}", i + 1));
            plates.push((plate.clone(), ink, [dx as f32, dy as f32]));
        }
        let Some((first, ..)) = plates.first() else {
            return Err(NodeError::MissingInput("plate1".into()));
        };
        let size = (first.width(), first.height());
        let inks: Vec<Rgb8> = plates.iter().map(|(_, ink, _)| *ink).collect();
        let set = ink_set(p.color("paper"), &inks)?;
        let layers: Vec<Layer<'_>> = plates
            .iter()
            .map(|(coverage, _, offset)| Layer {
                coverage,
                offset: *offset,
            })
            .collect();
        let grain = Grain {
            amount: p.f32("grain") / 100.0,
            scale: p.f32("grain_scale"),
            seed: cx.seed_for(p.seed("seed"), false),
        };
        let preview = overprint(&set, &layers, size, grain, cx.cancel).map_err(failed)?;
        image_out(rgb_image(preview)?)
    }))
}

fn register_plate(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("print.plate", 1, "Press plate")
            .describe(
                "Turns one coverage mask into a press-ready 1-bit plate: dot range limits, screening, \
                 registration and crop marks in a border, and film output (inverted and or mirrored).",
            )
            .input("mask", "Coverage", PortType::Mask)
            .output("indexed", "Plate", PortType::Indexed)
            .params(screen_params(45.0))
            .param(
                ParamSpec::float("min_dot", "Smallest dot", 5.0, 0.0, 50.0)
                    .unit(Unit::Percent)
                    .group("Dot range"),
            )
            .param(
                ParamSpec::float("max_dot", "Largest dot", 95.0, 50.0, 100.0)
                    .unit(Unit::Percent)
                    .group("Dot range"),
            )
            .param(
                ParamSpec::choice(
                    "range_mode",
                    "Outside the range",
                    "clip",
                    &[
                        ("clip", "Snap to paper, limit or solid"),
                        ("compress", "Squeeze tints into range"),
                    ],
                )
                .group("Dot range"),
            )
            .param(ParamSpec::bool("registration", "Registration marks", true).group("Marks"))
            .param(ParamSpec::bool("crop", "Crop marks", true).group("Marks"))
            .param(
                ParamSpec::float("margin", "Margin", 6.0, 0.0, 50.0)
                    .unit(Unit::Millimeters)
                    .describe("Border for the marks on each side; 0 for none.")
                    .group("Marks"),
            )
            .param(
                ParamSpec::bool("invert", "Invert (film)", false)
                    .describe("Swap ink and clear.")
                    .group("Film"),
            )
            .param(
                ParamSpec::bool("mirror", "Mirror (emulsion down)", false)
                    .describe("Flip left to right.")
                    .group("Film"),
            )
            .caps(Capabilities::GLOBAL.seeded()),
        |cx, inputs, p| {
            let coverage = input(inputs, 0, "mask", Value::as_mask)?;
            let range = DotRange {
                min: p.f32("min_dot") / 100.0,
                max: p.f32("max_dot") / 100.0,
                mode: RangeMode::from_name(p.str("range_mode")).unwrap_or_default(),
            };
            let limited = range.apply_plane(coverage);
            let screen = screen_of(cx, p)?;
            let mut plate = screen.screen(&limited, [0, 0], cx.cancel)?;
            let dpi = p.f64("dpi");
            let margin = (p.f64("margin") / 25.4 * dpi).round() as u32;
            if margin > 0 {
                let marks = Marks {
                    margin,
                    registration: p.bool("registration"),
                    crop: p.bool("crop"),
                    // A 0.1 mm hairline.
                    line: ((0.1 / 25.4 * dpi).round() as u32).max(1),
                };
                plate = with_marks(&plate, &marks);
            }
            let plate = film(&plate, p.bool("invert"), p.bool("mirror"));
            one(plate_value(plate, Rgb8::WHITE, Rgb8::BLACK)?)
        },
    ))
}

fn register_dot_gain(r: &mut Registry) -> Result<(), RegistryError> {
    let curve = [json!("curve")];
    let model = [json!("murray-davies")];
    r.register(FnNode::new(
        NodeMeta::new("print.dot_gain", 1, "Dot gain")
            .describe(
                "Compensates coverage for dot gain before screening, or simulates what the press prints. \
                 The model is Yule–Nielsen modified Murray–Davies fitted to the gain at 50%, or a measured \
                 curve from nominal to printed coverage.",
            )
            .input("mask", "Coverage", PortType::Mask)
            .output("mask", "Coverage", PortType::Mask)
            .param(ParamSpec::choice(
                "direction",
                "Direction",
                "compensate",
                &[
                    ("compensate", "Compensate (before screening)"),
                    ("simulate", "Simulate the press"),
                ],
            ))
            .param(ParamSpec::choice(
                "model",
                "Model",
                "murray-davies",
                &[
                    ("murray-davies", "Gain at 50% (Murray–Davies)"),
                    ("curve", "Measured curve"),
                ],
            ))
            .param(
                ParamSpec::float("gain", "Gain at 50%", 15.0, 0.0, 45.0)
                    .unit(Unit::Percent)
                    .describe("15 means a 50% dot prints as 65%.")
                    .when("model", &model),
            )
            .param(
                ParamSpec::float("density", "Solid density", 1.4, 0.3, 3.0)
                    .describe("Optical density of the solid ink.")
                    .when("model", &model),
            )
            .param(
                ParamSpec::curve("curve", "Printed coverage")
                    .describe("Nominal coverage across, printed coverage up.")
                    .when("model", &curve),
            )
            .caps(Capabilities::POINTWISE),
        |_, inputs, p| {
            let coverage = input(inputs, 0, "mask", Value::as_mask)?;
            let gain = if p.str("model") == "curve" {
                let points: Vec<[f32; 2]> = p.curve("curve").iter().map(|q| [q[0] as f32, q[1] as f32]).collect();
                DotGain::Curve(Curve::new(&points).map_err(failed)?)
            } else {
                DotGain::from_gain(p.f32("gain") / 100.0, p.f32("density"))
            };
            let out = if p.str("direction") == "simulate" {
                gain.printed_plane(coverage)
            } else {
                gain.compensate_plane(coverage)
            };
            one(mask(out))
        },
    ))
}

fn register_mosaic(r: &mut Registry) -> Result<(), RegistryError> {
    let mut ranges: Vec<(&str, &str)> = BUILTIN_MOSAICS.iter().map(|b| (b.name, b.description)).collect();
    ranges.push(("custom", "Custom (paste or connect a palette)"));
    let custom = [json!("custom")];
    r.register(FnNode::new(
        NodeMeta::new("print.mosaic", 1, "Physical mosaic")
            .describe(
                "Turns an image into a fuse-bead, brick or cross-stitch pattern: a grid in a real product's \
                 colours, a chart with a symbol per colour and a key with counts and finished size. Bead \
                 ranges ship built in; others come as a pasted list or a connected palette.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Colours", PortType::Palette)
            .output("indexed", "Pattern", PortType::Indexed)
            .output("chart", "Chart", PortType::Image)
            .param(ParamSpec::choice("range", "Colours", "hama-midi", &ranges))
            .param(
                ParamSpec::string("custom", "Colour list", "", true)
                    .describe("One colour per line: code,name,#rrggbb (or code,name,r,g,b, or #rrggbb).")
                    .when("range", &custom),
            )
            .param(
                ParamSpec::float("pitch", "Piece spacing", 0.0, 0.0, 50.0)
                    .unit(Unit::Millimeters)
                    .describe(
                        "Centre to centre: 5 for midi beads, 8 for brick studs, 25.4 / count for cross-stitch; \
                         0 uses the range's own (5 for custom).",
                    ),
            )
            .param(ParamSpec::int("columns", "Pieces across", 48, 2, 512))
            .param(ParamSpec::bool("dither", "Dither", false))
            .param(
                ParamSpec::float("strength", "Dither strength", 80.0, 0.0, 100.0)
                    .unit(Unit::Percent)
                    .when("dither", &[json!(true)]),
            )
            .param(ParamSpec::int("max_colors", "Most colours", 0, 0, 256).describe("0 for no limit."))
            .param(
                ParamSpec::int("cell", "Chart cell", 16, 4, 64)
                    .unit(Unit::Pixels)
                    .group("Chart"),
            )
            .param(ParamSpec::bool("legend", "Key", true).group("Chart"))
            .param(
                ParamSpec::int("board", "Pegboard side", 29, 0, 256)
                    .describe("Pegs per side, for the board count in the key; 0 leaves it out.")
                    .group("Chart"),
            )
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let image = image(inputs, 0, "image")?;
            let pitch = p.f32("pitch");
            let mut range = match optional(inputs, 1, Value::as_palette) {
                Some(palette) => MosaicPalette::from_palette("palette", 5.0, palette),
                None if p.str("range") == "custom" => {
                    MosaicPalette::parse("custom", 5.0, p.str("custom")).map_err(failed)?
                }
                None => MosaicPalette::builtin(p.str("range"))
                    .ok_or_else(|| NodeError::failed(format!("no colour range {:?}", p.str("range"))))?,
            };
            if pitch > 0.0 {
                range.pitch_mm = pitch;
            }
            let (cols, rows) = grid_size(image.width(), image.height(), p.u32("columns"));
            let rgb = rgb_of(image);
            cx.check()?;
            let small = rgb.map(|plane| area_average(&plane, cols, rows));
            let options = MosaicOptions {
                dither: p.bool("dither"),
                strength: p.f32("strength") / 100.0,
                max_colors: p.usize("max_colors"),
            };
            let indices = quantize([&small[0], &small[1], &small[2]], &range, &options, cx.cancel).map_err(failed)?;
            let bom = Bom::new(&indices, &range);
            let chart_options = ChartOptions {
                cell: p.u32("cell"),
                legend: p.bool("legend"),
                board: p.u32("board"),
                ..ChartOptions::default()
            };
            let picture = chart(&indices, &range, &bom, &chart_options);
            let scale = (image.width() as f32 / cols as f32).round().max(1.0) as u32;
            Ok(vec![
                Value::Indexed {
                    image: Arc::new(Indexed::new(indices, range.palette())),
                    scale,
                },
                Value::Image(Arc::new(rgb_image(picture)?)),
            ])
        },
    ))
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_screen(r)?;
    register_cmyk(r)?;
    register_spot(r)?;
    register_overprint(r)?;
    register_plate(r)?;
    register_dot_gain(r)?;
    register_mosaic(r)?;
    Ok(())
}
