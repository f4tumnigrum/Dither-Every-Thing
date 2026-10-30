//! `vector.*`: stylized results that keep their geometry: stipples, single lines, hatching, flow
//! lines, spirals, waves and contours, with path optimization, plus `convert.points_to_image` and
//! `convert.paths_to_image` for previews. Positions are composition pixels; encoders in
//! `dither_algo_vector::encode` turn the results into plotter, laser and print files.

use std::sync::Arc;

use dither_algo_vector::{
    ContourOptions, Density, DotSize, EngraveOptions, FlowField, FlowLineOptions, HatchOptions, OptimizeOptions,
    PoissonOptions, RasterOptions, SpiralOptions, StippleOptions, TspOptions, WaveOptions, color_stipples, contours,
    cross_hatch, engrave, even_levels, flow_lines, optimize, poisson, rasterize_paths, rasterize_points, scale_points,
    spiral, stipple, tsp, waves,
};
use dither_base::{Image, Path, PathSet, Plane, PointSet};
use dither_color::{Palette, Rgb8};
use dither_graph::node::{input, optional};
use dither_graph::param::Unit;
use dither_graph::{
    Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Quality, Registry, RegistryError,
    Signal, Value,
};
use serde_json::json;

use crate::common::{image_out, matte_param, one, space, space_param, tones, working};

/// Lloyd iterations at [`Quality::Draft`]: enough to see the distribution while dragging.
const DRAFT_ITERATIONS: u32 = 3;

fn vector_error(e: dither_algo_vector::Error) -> NodeError {
    match e {
        dither_algo_vector::Error::Cancelled(_) => NodeError::Cancelled,
        e => NodeError::failed(e),
    }
}

/// `scale`: work at 1/scale of the composition size; results are scaled back.
fn work_scale_param() -> ParamSpec {
    ParamSpec::int("scale", "Working scale", 1, 1, 16)
        .fixed()
        .describe("Compute at 1/scale of the composition size, for speed; positions are scaled back.")
}

/// Input 0 at the working scale: the flattened image, its tones (`0..=1`) and the composition
/// pixels per working pixel on each axis.
struct Working {
    image: Arc<Image>,
    tone: Plane<f32>,
    factor: [f32; 2],
}

fn working_tones(cx: &EvalCx<'_>, inputs: &[Option<Value>], p: &Params, scale: u32) -> Result<Working, NodeError> {
    let source = crate::common::image(inputs, 0, "image")?;
    let image = working(cx, inputs, 0, scale, p.color("matte"))?;
    let tone = tones(image.color_planes(), space(p));
    let factor = [
        source.width() as f32 / image.width() as f32,
        source.height() as f32 / image.height() as f32,
    ];
    Ok(Working { image, tone, factor })
}

fn density_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::float("gamma", "Contrast", 1.0, 0.2, 4.0)
            .describe("Density is (1 − tone)^contrast: higher empties the light tones."),
        ParamSpec::float("white", "Paper above", 0.97, 0.5, 1.01).describe("Tones at or above this get no marks."),
        space_param(),
        matte_param(),
    ]
}

fn dot_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::choice(
            "dot",
            "Dot size",
            "fixed",
            &[("fixed", "Fixed"), ("density", "By darkness")],
        ),
        ParamSpec::float("radius", "Radius", 1.0, 0.05, 50.0)
            .unit(Unit::Pixels)
            .when("dot", &[json!("fixed")]),
        ParamSpec::float("min_radius", "Light radius", 0.4, 0.0, 50.0)
            .unit(Unit::Pixels)
            .when("dot", &[json!("density")]),
        ParamSpec::float("max_radius", "Dark radius", 1.6, 0.05, 50.0)
            .unit(Unit::Pixels)
            .when("dot", &[json!("density")]),
    ]
}

/// The dot size in working pixels.
fn dot(p: &Params, factor: f32) -> DotSize {
    match p.str("dot") {
        "density" => DotSize::Density {
            min: p.f32("min_radius") / factor,
            max: p.f32("max_radius") / factor,
        },
        _ => DotSize::Fixed(p.f32("radius") / factor),
    }
}

/// Points from working pixels to composition pixels, in a set the size of the composition.
fn to_composition(set: &PointSet, factor: [f32; 2], size: (u32, u32)) -> PointSet {
    let mut out = if (factor[0] - factor[1]).abs() < 1e-6 {
        scale_points(set, factor[0])
    } else {
        let mut s = scale_points(set, factor[0]);
        for (q, original) in s.points.iter_mut().zip(&set.points) {
            q.y = original.y * factor[1];
        }
        s
    };
    out.width = size.0 as f32;
    out.height = size.1 as f32;
    out
}

fn points_value(set: PointSet) -> Value {
    Value::Points(Arc::new(set))
}

fn paths_value(set: PathSet) -> Value {
    Value::Paths(Arc::new(set))
}

/// The paper of a palette (its lightest color) and the rest as inks with their palette indices.
fn paper_and_inks(palette: &Palette) -> (Rgb8, Vec<(u16, Rgb8)>) {
    let colors = palette.colors();
    let lum = |c: &Rgb8| dither_color::luminance(c.linear());
    let paper = (0..colors.len())
        .max_by(|&a, &b| lum(&colors[a]).total_cmp(&lum(&colors[b])).then(b.cmp(&a)))
        .unwrap_or(0);
    let inks = colors
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != paper || colors.len() == 1)
        .map(|(i, c)| (i as u16, *c))
        .collect();
    (colors[paper], inks)
}

fn register_stipple(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("vector.stipple", 1, "Stipple")
            .describe(
                "Weighted Voronoi stippling (Secord 2002): dots placed by Lloyd relaxation over the darkness, \
                 evenly spaced and denser in the shadows. Shows partial results while it settles.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("points", "Points", PortType::Points)
            .param(ParamSpec::int("count", "Dots", 4000, 1, 200_000).log())
            .param(
                ParamSpec::int("iterations", "Iterations", 30, 0, 200)
                    .describe("Lloyd iterations at most; drafts stop after a few."),
            )
            .param(
                ParamSpec::float("tolerance", "Settled below", 0.02, 0.0, 2.0)
                    .unit(Unit::Pixels)
                    .describe("Stop once no dot moves farther than this in an iteration."),
            )
            .param(
                ParamSpec::bool("color", "Color stippling", false)
                    .describe("Dots in the palette's inks, its lightest color being the paper."),
            )
            .param(ParamSpec::palette("palette", "Palette", "#000000,#ffffff").when("color", &[json!(true)]))
            .params(density_params())
            .params(dot_params())
            .param(work_scale_param())
            .param(ParamSpec::seed("seed", "Seed"))
            .caps(Capabilities::GLOBAL.progressive().seeded()),
        |cx, inputs, p| {
            let scale = p.u32("scale").max(1);
            let Working { image, tone, factor } = working_tones(cx, inputs, p, scale)?;
            let iterations = if cx.quality == Quality::Draft {
                p.u32("iterations").min(DRAFT_ITERATIONS)
            } else {
                p.u32("iterations")
            };
            let options = StippleOptions {
                count: p.usize("count"),
                iterations,
                tolerance: p.f32("tolerance") / factor[0],
                dot: dot(p, factor[0]),
                seed: cx.seed_for(p.seed("seed"), false),
                report_every: 2,
                ..StippleOptions::default()
            };
            let size = cx.comp_size;
            let mut report = |progress: &dither_algo_vector::Progress<'_>| {
                if progress.iteration < iterations {
                    cx.partial(&points_value(to_composition(progress.points, factor, size)));
                }
                !cx.cancel.is_cancelled()
            };
            let result = if p.bool("color") {
                let palette = crate::common::palette(inputs, 1, p, "palette");
                let (paper, inks) = paper_and_inks(&palette);
                let rgb = crate::common::rgb_planes(&image);
                let ink_colors: Vec<[f32; 3]> = inks.iter().map(|(_, c)| c.linear()).collect();
                let mut densities = Density::inks([&rgb[0], &rgb[1], &rgb[2]], &ink_colors, paper.linear());
                let (gamma, white) = (p.f32("gamma"), p.f32("white"));
                if (gamma - 1.0).abs() > 1e-6 || white < 1.0 {
                    // The same contrast and paper cut as one-color stippling, on each ink's coverage.
                    let cut = Density::from_tones(&tone, 1.0, white);
                    densities = densities
                        .iter()
                        .map(|d| {
                            let plane = Plane::from_fn(d.width(), d.height(), |x, y| {
                                let v = d.plane().get(x, y);
                                if cut.plane().get(x, y) > 0.0 {
                                    libm::powf(v, gamma)
                                } else {
                                    0.0
                                }
                            });
                            Density::from_plane(&plane)
                        })
                        .collect();
                }
                let mut result = color_stipples(&densities, &options, &mut report, cx.cancel).map_err(vector_error)?;
                for q in &mut result.points.points {
                    q.color = inks.get(usize::from(q.color)).map_or(0, |(i, _)| *i);
                }
                result
            } else {
                let density = Density::from_tones(&tone, p.f32("gamma"), p.f32("white"));
                stipple(&density, &options, &mut report, cx.cancel).map_err(vector_error)?
            };
            cx.check()?;
            one(points_value(to_composition(&result.points, factor, size)))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.poisson", 1, "Poisson dots")
            .describe(
                "Fast stippling by Poisson-disk sampling: dots never closer than a spacing that shrinks with \
                 darkness. One pass, no relaxation.",
            )
            .input("image", "Image", PortType::Image)
            .output("points", "Points", PortType::Points)
            .param(
                ParamSpec::float("spacing", "Spacing in black", 3.0, 0.5, 100.0)
                    .unit(Unit::Pixels)
                    .describe("The closest two dots may be, in the darkest tones."),
            )
            .param(
                ParamSpec::float("max_spacing", "Largest spacing", 40.0, 1.0, 400.0)
                    .unit(Unit::Pixels)
                    .describe("Light tones beyond this spacing are thinned at random instead."),
            )
            .params(density_params())
            .params(dot_params())
            .param(work_scale_param())
            .param(ParamSpec::seed("seed", "Seed"))
            .caps(Capabilities::GLOBAL.seeded()),
        |cx, inputs, p| {
            let scale = p.u32("scale").max(1);
            let Working { tone, factor, .. } = working_tones(cx, inputs, p, scale)?;
            let density = Density::from_tones(&tone, p.f32("gamma"), p.f32("white"));
            let options = PoissonOptions {
                radius: p.f32("spacing") / factor[0],
                max_radius: p.f32("max_spacing").max(p.f32("spacing")) / factor[0],
                dot: dot(p, factor[0]),
                seed: cx.seed_for(p.seed("seed"), false),
                ..PoissonOptions::default()
            };
            let set = poisson(&density, &options, cx.cancel).map_err(vector_error)?;
            one(points_value(to_composition(&set, factor, cx.comp_size)))
        },
    ))?;
    Ok(())
}

/// The angle of hatch layer `k` from the first: `0, step, step/2, 3·step/2, step/4, …`, so each
/// new layer splits the widest gap between the directions so far (for `step` = 90°: 0°, 90°, 45°,
/// 135°, the classic four).
fn layer_angle(k: usize, step: f32) -> f32 {
    match k {
        0 => 0.0,
        1 => step,
        _ => {
            let parts = 1usize << (usize::BITS - 1 - k.leading_zeros());
            step * (2 * (k - parts) + 1) as f32 / parts as f32
        }
    }
}

fn register_lines(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("vector.tsp", 1, "Single line (TSP)")
            .describe(
                "Joins points into one unbroken line: a nearest-neighbour tour improved by 2-opt and Or-opt. \
                 Points of different colors get a line per pen.",
            )
            .input("points", "Points", PortType::Points)
            .output("paths", "Paths", PortType::Paths)
            .param(ParamSpec::bool("closed", "Closed loop", false))
            .param(ParamSpec::bool("per_color", "A line per color", true))
            .param(ParamSpec::bool("two_opt", "2-opt", true))
            .param(ParamSpec::bool("or_opt", "Or-opt", true))
            .param(
                ParamSpec::int("max_moves", "Most improvements", 0, 0, 100_000_000)
                    .describe("Stop improving after this many moves; 0 for no limit. Drafts skip improving."),
            )
            .param(ParamSpec::int("neighbours", "Candidates", 8, 3, 32).describe("Neighbours tried per point."))
            .caps(Capabilities::GLOBAL.progressive()),
        |cx, inputs, p| {
            let set = input(inputs, 0, "points", |v| match v {
                Value::Points(s) => Some(s),
                _ => None,
            })?;
            let mut colors: Vec<u16> = if p.bool("per_color") {
                set.points.iter().map(|q| q.color).collect()
            } else {
                vec![0]
            };
            colors.sort_unstable();
            colors.dedup();
            let draft = cx.quality == Quality::Draft;
            let options = TspOptions {
                neighbours: p.usize("neighbours"),
                two_opt: p.bool("two_opt") && !draft,
                or_opt: p.bool("or_opt") && !draft,
                max_moves: p.usize("max_moves"),
                closed: p.bool("closed"),
                report_every: (set.points.len() / 2).max(2000),
                ..TspOptions::default()
            };
            let mut out = PathSet {
                width: set.width,
                height: set.height,
                ..PathSet::default()
            };
            for color in colors {
                cx.check()?;
                let members: Vec<usize> = (0..set.points.len())
                    .filter(|&i| !p.bool("per_color") || set.points[i].color == color)
                    .collect();
                let points: Vec<[f32; 2]> = members.iter().map(|&i| [set.points[i].x, set.points[i].y]).collect();
                let done = out.paths.clone();
                let path_of = |order: &[u32]| Path {
                    points: order.iter().map(|&i| points[i as usize]).collect(),
                    closed: options.closed,
                    layer: color,
                    width: 0.0,
                };
                let mut report = |progress: &dither_algo_vector::TourProgress<'_>| {
                    let mut partial = PathSet {
                        paths: done.clone(),
                        ..out.clone()
                    };
                    partial.paths.push(path_of(progress.order));
                    cx.partial(&paths_value(partial));
                    !cx.cancel.is_cancelled()
                };
                let tour = tsp(&points, &options, None, &mut report, cx.cancel).map_err(vector_error)?;
                if !tour.order.is_empty() {
                    out.paths.push(path_of(&tour.order));
                }
            }
            cx.check()?;
            one(paths_value(out))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.hatch", 1, "Hatching")
            .describe(
                "Pen-and-ink hatching: layers of parallel lines, each appearing below its own tone, or engraving: \
                 one set of lines whose width follows the darkness.",
            )
            .input("image", "Image", PortType::Image)
            .output("paths", "Paths", PortType::Paths)
            .param(ParamSpec::choice(
                "style",
                "Style",
                "cross",
                &[("cross", "Cross-hatching"), ("engrave", "Engraving")],
            ))
            .param(ParamSpec::int("layers", "Layers", 4, 1, 8).when("style", &[json!("cross")]))
            .param(ParamSpec::float("angle", "Angle", 45.0, -180.0, 180.0).unit(Unit::Degrees))
            .param(
                ParamSpec::float("angle_step", "Angle between layers", 90.0, -180.0, 180.0)
                    .unit(Unit::Degrees)
                    .when("style", &[json!("cross")]),
            )
            .param(ParamSpec::float("spacing", "Spacing", 6.0, 0.5, 200.0).unit(Unit::Pixels))
            .param(
                ParamSpec::float("top", "First layer below", 0.85, 0.0, 1.0)
                    .describe("Layer k of n appears below top·(n − k)/n.")
                    .when("style", &[json!("cross")]),
            )
            .param(ParamSpec::bool("layer_per_hatch", "A pen per layer", false).when("style", &[json!("cross")]))
            .param(
                ParamSpec::float("max_width", "Widest line", 5.0, 0.05, 200.0)
                    .unit(Unit::Pixels)
                    .when("style", &[json!("engrave")]),
            )
            .param(
                ParamSpec::float("min_width", "Thinnest line", 0.3, 0.0, 200.0)
                    .unit(Unit::Pixels)
                    .when("style", &[json!("engrave")]),
            )
            .param(ParamSpec::int("levels", "Width levels", 8, 1, 64).when("style", &[json!("engrave")]))
            .param(
                ParamSpec::float("pen", "Fill with pen width", 0.0, 0.0, 50.0)
                    .unit(Unit::Pixels)
                    .describe("Above 0, wide lines are filled with parallel strokes of this width, for plotters.")
                    .when("style", &[json!("engrave")]),
            )
            .param(ParamSpec::float("white", "Paper above", 0.97, 0.5, 1.01).when("style", &[json!("engrave")]))
            .param(ParamSpec::bool("serpentine", "Back and forth", true))
            .param(space_param())
            .param(matte_param())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let tone = working_tones(cx, inputs, p, 1)?.tone;
            let set = if p.str("style") == "engrave" {
                let options = EngraveOptions {
                    angle: p.f32("angle"),
                    spacing: p.f32("spacing"),
                    max_width: p.f32("max_width"),
                    min_width: p.f32("min_width"),
                    white: p.f32("white"),
                    levels: p.u32("levels"),
                    passes: (p.f32("pen") > 0.0).then(|| p.f32("pen")),
                    serpentine: p.bool("serpentine"),
                    ..EngraveOptions::default()
                };
                engrave(&tone, &options, cx.cancel)
            } else {
                let mut options = HatchOptions {
                    serpentine: p.bool("serpentine"),
                    layer_per_hatch: p.bool("layer_per_hatch"),
                    ..HatchOptions::even(p.usize("layers"), 0.0, 0.0, p.f32("spacing"), p.f32("top"))
                };
                for (k, layer) in options.layers.iter_mut().enumerate() {
                    layer.angle = p.f32("angle") + layer_angle(k, p.f32("angle_step"));
                }
                cross_hatch(&tone, &options, cx.cancel)
            }
            .map_err(vector_error)?;
            one(paths_value(set))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.flow_lines", 1, "Flow lines")
            .describe(
                "Evenly spaced streamlines (Jobard and Lefer 1997) along a flow field, closer together in the \
                 dark. Without a field, lines follow the picture's isophotes.",
            )
            .input("image", "Image", PortType::Image)
            .optional_input("flow", "Flow field", PortType::Image)
            .output("paths", "Paths", PortType::Paths)
            .param(ParamSpec::float("min_separation", "Spacing in black", 3.0, 0.5, 100.0).unit(Unit::Pixels))
            .param(ParamSpec::float("max_separation", "Spacing in light", 10.0, 0.5, 200.0).unit(Unit::Pixels))
            .param(
                ParamSpec::float("test", "Approach", 0.5, 0.05, 1.0)
                    .describe("How close a growing line may come to another, as a fraction of the spacing."),
            )
            .param(ParamSpec::float("step", "Step", 1.0, 0.1, 10.0).unit(Unit::Pixels))
            .param(ParamSpec::float("min_length", "Shortest line", 8.0, 0.0, 1000.0).unit(Unit::Pixels))
            .param(ParamSpec::float("white", "Paper above", 0.95, 0.5, 1.01))
            .param(
                ParamSpec::float("min_strength", "Weakest flow", 0.0, 0.0, 1.0)
                    .describe("Lines stop where the field's strength (its blue channel) is below this."),
            )
            .param(
                ParamSpec::int("smoothing", "Isophote smoothing", 3, 0, 32)
                    .unit(Unit::Pixels)
                    .describe("When no field is connected: how far the structure tensor is averaged."),
            )
            .param(ParamSpec::bool("modulate", "Width by darkness", false))
            .param(
                ParamSpec::float("min_width", "Light width", 0.3, 0.0, 50.0)
                    .unit(Unit::Pixels)
                    .when("modulate", &[json!(true)]),
            )
            .param(
                ParamSpec::float("max_width", "Dark width", 2.0, 0.0, 50.0)
                    .unit(Unit::Pixels)
                    .when("modulate", &[json!(true)]),
            )
            .param(space_param())
            .param(matte_param())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let tone = working_tones(cx, inputs, p, 1)?.tone;
            let field = match optional(inputs, 1, Value::as_image) {
                Some(image) => FlowField::from_image(image).map_err(vector_error)?,
                None => FlowField::isophotes(&tone, p.u32("smoothing")),
            };
            let options = FlowLineOptions {
                min_separation: p.f32("min_separation"),
                max_separation: p.f32("max_separation").max(p.f32("min_separation")),
                test: p.f32("test"),
                step: p.f32("step"),
                min_length: p.f32("min_length"),
                white: p.f32("white"),
                min_strength: p.f32("min_strength"),
                width: p.bool("modulate").then(|| (p.f32("min_width"), p.f32("max_width"))),
                ..FlowLineOptions::default()
            };
            one(paths_value(
                flow_lines(&tone, &field, &options, cx.cancel).map_err(vector_error)?,
            ))
        },
    ))?;
    Ok(())
}

fn wave_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::float("spacing", "Spacing", 5.0, 0.5, 200.0).unit(Unit::Pixels),
        ParamSpec::float("amplitude", "Amplitude", 0.9, 0.0, 1.5)
            .describe("The widest wiggle, as a fraction of half the spacing."),
        ParamSpec::float("min_frequency", "Light frequency", 0.05, 0.0, 2.0)
            .describe("Wiggles per pixel in the lightest inked tones."),
        ParamSpec::float("max_frequency", "Dark frequency", 0.5, 0.0, 2.0).describe("Wiggles per pixel in black."),
        ParamSpec::float("gamma", "Contrast", 1.0, 0.2, 4.0),
        space_param(),
        matte_param(),
    ]
}

fn register_patterns(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("vector.spiral", 1, "Spiral")
            .describe("One spiral line whose wiggle grows with the darkness: a single stroke for a plotter.")
            .input("image", "Image", PortType::Image)
            .output("paths", "Paths", PortType::Paths)
            .params(wave_params())
            .param(ParamSpec::vec2("center", "Center", [0.5, 0.5], 0.0, 1.0))
            .param(ParamSpec::bool("inscribed", "Stay in the circle", false))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let tone = working_tones(cx, inputs, p, 1)?.tone;
            let c = p.vec2("center");
            let options = SpiralOptions {
                center: [c[0] as f32, c[1] as f32],
                spacing: p.f32("spacing"),
                amplitude: p.f32("amplitude"),
                frequency: (p.f32("min_frequency"), p.f32("max_frequency")),
                gamma: p.f32("gamma"),
                inscribed: p.bool("inscribed"),
                ..SpiralOptions::default()
            };
            one(paths_value(spiral(&tone, &options, cx.cancel).map_err(vector_error)?))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.waves", 1, "Waves")
            .describe("Rows of sine waves whose amplitude and frequency grow with the darkness.")
            .input("image", "Image", PortType::Image)
            .output("paths", "Paths", PortType::Paths)
            .params(wave_params())
            .param(ParamSpec::bool("single_line", "One line", true).describe("Join the rows end to end."))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let tone = working_tones(cx, inputs, p, 1)?.tone;
            let options = WaveOptions {
                spacing: p.f32("spacing"),
                amplitude: p.f32("amplitude"),
                frequency: (p.f32("min_frequency"), p.f32("max_frequency")),
                gamma: p.f32("gamma"),
                single_line: p.bool("single_line"),
                ..WaveOptions::default()
            };
            one(paths_value(waves(&tone, &options, cx.cancel).map_err(vector_error)?))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.contours", 1, "Contours")
            .describe("Contour lines of the tone at evenly spaced levels, by marching squares.")
            .input("image", "Image", PortType::Image)
            .output("paths", "Paths", PortType::Paths)
            .param(ParamSpec::int("levels", "Levels", 6, 1, 64))
            .param(
                ParamSpec::bool("close", "Close at the edges", true)
                    .describe("Treat the outside as paper, so contours close along the border."),
            )
            .param(ParamSpec::bool("layer_per_level", "A pen per level", false))
            .param(ParamSpec::float("min_length", "Shortest contour", 4.0, 0.0, 1000.0).unit(Unit::Pixels))
            .param(
                ParamSpec::int("scale", "Working scale", 1, 1, 16)
                    .fixed()
                    .describe("Trace at 1/scale of the size: smoother, fewer contours."),
            )
            .param(space_param())
            .param(matte_param())
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let scale = p.u32("scale").max(1);
            let Working { tone, factor, .. } = working_tones(cx, inputs, p, scale)?;
            let options = ContourOptions {
                levels: even_levels(p.usize("levels")),
                close: p.bool("close").then_some(1.0),
                layer_per_level: p.bool("layer_per_level"),
                min_length: p.f32("min_length") / factor[0],
            };
            let mut set = contours(&tone, &options, cx.cancel).map_err(vector_error)?;
            for path in &mut set.paths {
                for q in &mut path.points {
                    *q = [q[0] * factor[0], q[1] * factor[1]];
                }
            }
            (set.width, set.height) = (cx.comp_size.0 as f32, cx.comp_size.1 as f32);
            one(paths_value(set))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("vector.optimize", 1, "Optimize paths")
            .describe(
                "Prepares paths for a plotter: joins paths that touch, simplifies them (Ramer–Douglas–Peucker) \
                 and orders them to cut pen-up travel. Also outputs the travel saved.",
            )
            .input("paths", "Paths", PortType::Paths)
            .output("paths", "Paths", PortType::Paths)
            .output("saved", "Travel saved", PortType::Signal)
            .param(
                ParamSpec::float("merge", "Join within", 0.5, -1.0, 50.0)
                    .unit(Unit::Pixels)
                    .describe("Join paths whose ends are this close; below 0 to keep them apart."),
            )
            .param(
                ParamSpec::float("simplify", "Simplify", 0.1, 0.0, 20.0)
                    .unit(Unit::Pixels)
                    .describe("Drop points that move the line less than this; 0 to keep every point."),
            )
            .param(ParamSpec::bool("reorder", "Reorder", true))
            .param(ParamSpec::int("passes", "2-opt passes", 8, 0, 100).when("reorder", &[json!(true)]))
            .caps(Capabilities::GLOBAL),
        |cx, inputs, p| {
            let set = input(inputs, 0, "paths", |v| match v {
                Value::Paths(s) => Some(s),
                _ => None,
            })?;
            cx.check()?;
            let options = OptimizeOptions {
                merge: p.f32("merge"),
                simplify: p.f32("simplify"),
                reorder: p.bool("reorder"),
                passes: p.u32("passes"),
            };
            let (out, report) = optimize(set, &options);
            Ok(vec![
                paths_value(out),
                Value::Signal(Signal::Scalar(report.travel_saved())),
            ])
        },
    ))?;
    Ok(())
}

fn preview_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::palette("palette", "Inks", "#000000,#ffffff")
            .describe("Colors by point color or path layer, where the paths do not name their own pens."),
        ParamSpec::color("background", "Paper", Rgb8::WHITE),
        ParamSpec::float("scale", "Scale", 1.0, 0.05, 16.0).describe("Output pixels per composition pixel."),
    ]
}

fn raster_options(inputs: &[Option<Value>], p: &Params) -> RasterOptions {
    let palette = crate::common::palette(inputs, 1, p, "palette");
    RasterOptions {
        scale: p.f32("scale"),
        background: p.color("background").linear(),
        colors: palette.colors().iter().map(|c| c.linear()).collect(),
        ..RasterOptions::default()
    }
}

fn register_previews(r: &mut Registry) -> Result<(), RegistryError> {
    r.register(FnNode::new(
        NodeMeta::new("convert.points_to_image", 1, "Points to image")
            .describe("Draws dots as anti-aliased discs, colored by palette index.")
            .input("points", "Points", PortType::Points)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("image", "Image", PortType::Image)
            .params(preview_params())
            .param(ParamSpec::float("radius_scale", "Dot scale", 1.0, 0.0, 10.0)),
        |_, inputs, p| {
            let set = input(inputs, 0, "points", |v| match v {
                Value::Points(s) => Some(s),
                _ => None,
            })?;
            let options = RasterOptions {
                radius_scale: p.f32("radius_scale"),
                ..raster_options(inputs, p)
            };
            image_out(rasterize_points(set, &options))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("convert.paths_to_image", 1, "Paths to image")
            .describe("Draws paths as anti-aliased strokes in their pens' colors and widths.")
            .input("paths", "Paths", PortType::Paths)
            .optional_input("palette", "Palette", PortType::Palette)
            .output("image", "Image", PortType::Image)
            .params(preview_params())
            .param(
                ParamSpec::float("width", "Stroke width", 1.0, 0.01, 100.0)
                    .unit(Unit::Pixels)
                    .describe("For paths and pens without a width of their own."),
            ),
        |_, inputs, p| {
            let set = input(inputs, 0, "paths", |v| match v {
                Value::Paths(s) => Some(s),
                _ => None,
            })?;
            let options = RasterOptions {
                width: p.f32("width"),
                ..raster_options(inputs, p)
            };
            image_out(rasterize_paths(set, &options))
        },
    ))?;
    Ok(())
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    register_stipple(r)?;
    register_lines(r)?;
    register_patterns(r)?;
    register_previews(r)?;
    Ok(())
}
