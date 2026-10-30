//! The `vector.*` nodes and the point and path previews, run through `testing::run`.

use std::sync::{Arc, Mutex};

use dither_base::clock::NoClock;
use dither_base::{CancelToken, PathSet, Plane, PointSet};
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Request, Signal, Value, evaluate,
};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, ramp, run};
use serde_json::json;

fn points(value: &Value) -> &PointSet {
    match value {
        Value::Points(p) => p,
        other => panic!("not points: {:?}", other.port_type()),
    }
}

fn paths(value: &Value) -> &PathSet {
    match value {
        Value::Paths(p) => p,
        other => panic!("not paths: {:?}", other.port_type()),
    }
}

fn image(plane: Plane<f32>) -> Value {
    Value::Image(Arc::new(image_of(vec![plane], None).unwrap()))
}

/// Dark on the left half, light on the right.
fn halves(width: u32, height: u32) -> Value {
    image(Plane::from_fn(
        width,
        height,
        |x, _| if x < width / 2 { 0.05 } else { 0.6 },
    ))
}

#[test]
fn stipple_places_the_count_with_more_dots_in_the_dark() {
    let registry = builtins();
    let out = run(
        &registry,
        "vector.stipple",
        &[("count", json!(600)), ("iterations", json!(8))],
        &[Some(halves(96, 64)), None],
    )
    .unwrap();
    let set = points(&out[0]);
    assert_eq!(set.points.len(), 600);
    assert_eq!((set.width, set.height), (96.0, 64.0));
    let dark = set.points.iter().filter(|p| p.x < 48.0).count();
    assert!(dark > 2 * (600 - dark), "{dark} of 600 in the dark half");
    assert!(
        set.points
            .iter()
            .all(|p| (0.0..=96.0).contains(&p.x) && (0.0..=64.0).contains(&p.y))
    );
}

/// Stipples a gradient in a graph at `quality`, returning the final count and the point counts of
/// every partial result sent on the way.
fn stipple_in_graph(quality: Quality) -> (usize, Vec<usize>) {
    let registry = builtins();
    let mut comp = Composition::new("main", 64, 48);
    comp.nodes.insert("src".into(), NodeInstance::new("source.gradient", 1));
    comp.nodes.insert(
        "dots".into(),
        NodeInstance::new("vector.stipple", 1)
            .with("count", json!(150))
            .with("iterations", json!(12))
            .with("tolerance", json!(0.0)),
    );
    comp.edges.push(dither_graph::doc::Edge {
        from: PortRef::new("src", "image"),
        to: PortRef::new("dots", "image"),
    });
    comp.outputs = vec![PortRef::new("dots", "points")];
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project.check(&registry).unwrap();
    let seen = Mutex::new(Vec::new());
    let sink = |node: &str, value: &Value| {
        assert_eq!(node, "dots");
        seen.lock().unwrap().push(points(value).points.len());
    };
    let (cache, cancel) = (Cache::new(16 << 20), CancelToken::new());
    let env = Env {
        registry: &registry,
        cache: &cache,
        assets: &NoAssets,
        expressions: None,
        cancel: &cancel,
        clock: &NoClock,
        states: None,
        partial: Some(&sink),
    };
    let request = Request {
        comp: "main".into(),
        target: Some(PortRef::new("dots", "points")),
        time: Rational::ZERO,
        quality,
    };
    let done = evaluate(&project, &request, &env).unwrap();
    let count = points(&done.value).points.len();
    (count, seen.into_inner().unwrap())
}

#[test]
fn stipple_sends_partial_results_and_drafts_stop_early() {
    let (count, partials) = stipple_in_graph(Quality::Preview);
    assert_eq!(count, 150);
    // A report every two iterations before the last: 2, 4, …, 10.
    assert_eq!(partials, vec![150; 5]);
    let (count, draft) = stipple_in_graph(Quality::Draft);
    assert_eq!(count, 150);
    assert!(draft.len() < partials.len(), "{draft:?}");
}

#[test]
fn stipple_scales_positions_back_from_the_working_size() {
    let registry = builtins();
    let out = run(
        &registry,
        "vector.stipple",
        &[
            ("count", json!(200)),
            ("iterations", json!(4)),
            ("scale", json!(2)),
            ("dot", json!("density")),
        ],
        &[Some(ramp(128, 64)), None],
    )
    .unwrap();
    let set = points(&out[0]);
    assert_eq!(set.points.len(), 200);
    assert_eq!((set.width, set.height), (128.0, 64.0));
    assert!(set.points.iter().any(|p| p.x > 64.0));
    // Radii by darkness, in composition pixels.
    assert!(set.points.iter().all(|p| (0.4 - 1e-4..=1.6 + 1e-4).contains(&p.radius)));
}

#[test]
fn color_stipples_use_the_palette_inks() {
    let registry = builtins();
    let out = run(
        &registry,
        "vector.stipple",
        &[
            ("count", json!(300)),
            ("iterations", json!(4)),
            ("color", json!(true)),
            ("palette", json!("#ffffff,#ff0000,#0000ff,#000000")),
        ],
        &[Some(chart(64, 48)), None],
    )
    .unwrap();
    let set = points(&out[0]);
    let used: std::collections::BTreeSet<u16> = set.points.iter().map(|p| p.color).collect();
    assert!(!used.contains(&0), "paper is never an ink: {used:?}");
    assert!(used.len() >= 2, "{used:?}");
}

#[test]
fn poisson_dots_are_denser_in_the_dark() {
    let registry = builtins();
    let out = run(
        &registry,
        "vector.poisson",
        &[("spacing", json!(2.5))],
        &[Some(halves(80, 40))],
    )
    .unwrap();
    let set = points(&out[0]);
    let dark = set.points.iter().filter(|p| p.x < 40.0).count();
    assert!(dark > 2 * (set.points.len() - dark), "{dark} of {}", set.points.len());
}

#[test]
fn tsp_joins_points_into_one_line_per_color() {
    let registry = builtins();
    let dots = run(
        &registry,
        "vector.stipple",
        &[("count", json!(300)), ("iterations", json!(2))],
        &[Some(ramp(64, 64)), None],
    )
    .unwrap();
    let out = run(&registry, "vector.tsp", &[], &[Some(dots[0].clone())]).unwrap();
    let set = paths(&out[0]);
    assert_eq!(set.paths.len(), 1);
    assert_eq!(set.paths[0].points.len(), 300);
    let closed = run(
        &registry,
        "vector.tsp",
        &[("closed", json!(true))],
        &[Some(dots[0].clone())],
    )
    .unwrap();
    assert!(paths(&closed[0]).paths[0].closed);
}

#[test]
fn hatching_and_engraving_draw_more_in_the_dark() {
    let registry = builtins();
    for style in ["cross", "engrave"] {
        let out = run(
            &registry,
            "vector.hatch",
            &[("style", json!(style))],
            &[Some(ramp(120, 60))],
        )
        .unwrap();
        let set = paths(&out[0]);
        assert!(!set.paths.is_empty(), "{style}");
        let ink = |x0: f32, x1: f32| -> f32 {
            set.paths
                .iter()
                .filter(|p| p.points.iter().all(|q| (x0..x1).contains(&q[0])))
                .map(|p| {
                    let w = if p.width > 0.0 { p.width } else { 1.0 };
                    p.points
                        .windows(2)
                        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
                        .sum::<f32>()
                        * w
                })
                .sum()
        };
        assert!(ink(0.0, 40.0) > 1.5 * ink(80.0, 120.0), "{style}");
    }
}

#[test]
fn flow_lines_follow_a_connected_field() {
    let registry = builtins();
    let (w, h) = (60, 40);
    // A vertical flow field: (0, 1) everywhere, full strength.
    let field = Value::Image(Arc::new(
        image_of(
            vec![Plane::new(w, h, 0.0), Plane::new(w, h, 1.0), Plane::new(w, h, 1.0)],
            None,
        )
        .unwrap(),
    ));
    let dark = image(Plane::new(w, h, 0.0));
    let out = run(
        &registry,
        "vector.flow_lines",
        &[("min_separation", json!(4.0)), ("max_separation", json!(4.0))],
        &[Some(dark.clone()), Some(field)],
    )
    .unwrap();
    let set = paths(&out[0]);
    assert!((12..=16).contains(&set.paths.len()), "{}", set.paths.len());
    for p in &set.paths {
        assert!(
            p.points.iter().all(|q| (q[0] - p.points[0][0]).abs() < 1e-3),
            "not vertical"
        );
    }
    // Without a field the picture's own isophotes are used.
    let radial = image(Plane::from_fn(64, 64, |x, y| {
        ((x as f32 - 32.0).hypot(y as f32 - 32.0) / 48.0).min(0.9)
    }));
    let own = run(&registry, "vector.flow_lines", &[], &[Some(radial), None]).unwrap();
    assert!(!paths(&own[0]).paths.is_empty());
}

#[test]
fn spiral_and_waves_are_single_lines() {
    let registry = builtins();
    for kind in ["vector.spiral", "vector.waves"] {
        let out = run(&registry, kind, &[], &[Some(ramp(80, 60))]).unwrap();
        let set = paths(&out[0]);
        assert_eq!(set.paths.len(), 1, "{kind}");
        assert!(set.paths[0].points.len() > 100, "{kind}");
    }
}

#[test]
fn contours_of_a_ramp_are_one_per_level() {
    let registry = builtins();
    let out = run(
        &registry,
        "vector.contours",
        &[("levels", json!(4)), ("close", json!(false))],
        &[Some(ramp(100, 30))],
    )
    .unwrap();
    let set = paths(&out[0]);
    assert_eq!(set.paths.len(), 4);
    assert!(set.paths.iter().all(|p| !p.closed));
}

#[test]
fn optimize_reports_the_travel_it_saves() {
    let registry = builtins();
    let hatch = run(
        &registry,
        "vector.hatch",
        &[("serpentine", json!(false))],
        &[Some(ramp(100, 100))],
    )
    .unwrap();
    let before = paths(&hatch[0]);
    let out = run(&registry, "vector.optimize", &[], &[Some(hatch[0].clone())]).unwrap();
    let after = paths(&out[0]);
    assert!(after.paths.len() <= before.paths.len());
    let Value::Signal(Signal::Scalar(saved)) = out[1] else {
        panic!("no travel")
    };
    assert!(saved > 0.0, "{saved}");
    assert!((after.length() - before.length()).abs() < before.length() * 0.01);
}

#[test]
fn previews_draw_points_and_paths() {
    let registry = builtins();
    let dots = run(
        &registry,
        "vector.stipple",
        &[("count", json!(200)), ("iterations", json!(2)), ("radius", json!(1.5))],
        &[Some(halves(64, 32)), None],
    )
    .unwrap();
    let out = run(
        &registry,
        "convert.points_to_image",
        &[("scale", json!(2.0))],
        &[Some(dots[0].clone()), None],
    )
    .unwrap();
    let Value::Image(img) = &out[0] else { panic!() };
    assert_eq!((img.width(), img.height()), (128, 64));
    let mean = |x0: u32, x1: u32| {
        let p = &img.planes()[0];
        let mut sum = 0.0;
        for y in 0..p.height() {
            for x in x0..x1 {
                sum += p.get(x, y);
            }
        }
        sum / ((x1 - x0) * p.height()) as f32
    };
    assert!(mean(0, 64) < mean(64, 128), "the dark half is darker");

    let lines = run(&registry, "vector.waves", &[], &[Some(ramp(64, 32))]).unwrap();
    let out = run(
        &registry,
        "convert.paths_to_image",
        &[("palette", json!("#ff0000")), ("width", json!(1.5))],
        &[Some(lines[0].clone()), None],
    )
    .unwrap();
    let Value::Image(img) = &out[0] else { panic!() };
    // Red ink: green drops where the line is, red stays.
    let (r, g) = (&img.planes()[0], &img.planes()[1]);
    assert!(g.as_slice().iter().any(|&v| v < 0.2));
    assert!(r.as_slice().iter().all(|&v| v > 0.99));
}
