//! The `halftone.*` nodes, run alone through `testing::run`, frame by frame with state, and in a
//! graph for progressive results.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use dither_algo_halftone::{ALGORITHMS, flicker};
use dither_base::clock::NoClock;
use dither_base::{CancelToken, Plane, ThresholdMap, hash};
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, EvalCx, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Request, Temporal, Value,
    evaluate,
};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, indices, ramp, run};
use serde_json::{Value as Json, json};

const NODES: [&str; 15] = [
    "halftone.dither",
    "halftone.threshold",
    "halftone.adaptive_threshold",
    "halftone.ordered",
    "halftone.noise",
    "halftone.diffusion",
    "halftone.dot_diffusion",
    "halftone.yliluoma",
    "halftone.knoll",
    "halftone.pattern",
    "halftone.dbs",
    "halftone.channels",
    "halftone.duotone",
    "halftone.hysteresis",
    "halftone.stable_diffusion",
];

fn gray(plane: Plane<f32>) -> Value {
    Value::Image(Arc::new(image_of(vec![plane], None).unwrap()))
}

fn palette_len(value: &Value) -> usize {
    match value {
        Value::Indexed { image, .. } => image.palette().len(),
        other => panic!("not indexed: {:?}", other.port_type()),
    }
}

fn used(value: &Value) -> BTreeSet<u8> {
    indices(value).as_slice().iter().copied().collect()
}

#[test]
fn every_node_quantizes_to_its_palette() {
    let registry = builtins();
    for kind in NODES {
        for input in [ramp(40, 24), chart(40, 24)] {
            let out = run(&registry, kind, &[], &[Some(input), None]).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let n = palette_len(&out[0]);
            assert!(
                indices(&out[0]).as_slice().iter().all(|&i| usize::from(i) < n),
                "{kind}"
            );
            assert_eq!(out[0].size(), Some((40, 24)), "{kind}");
        }
    }
}

#[test]
fn dither_runs_every_listed_method() {
    let registry = builtins();
    for algorithm in ALGORITHMS {
        for palette in ["1bit", "pico-8"] {
            let out = run(
                &registry,
                "halftone.dither",
                &[("algorithm", json!(algorithm.name)), ("palette", json!(palette))],
                &[Some(chart(24, 16)), None],
            )
            .unwrap_or_else(|e| panic!("{}: {e}", algorithm.name));
            assert!(used(&out[0]).len() >= 2, "{} on {palette}", algorithm.name);
        }
    }
}

#[test]
fn ordered_follows_a_threshold_map_on_its_port() {
    let registry = builtins();
    // Thresholds 1/4 and 3/4 side by side: a half tone lights the left column only.
    let map = ThresholdMap {
        thresholds: Plane::from_vec(2, 1, vec![16384, 49152]).unwrap(),
    };
    let input = gray(Plane::new(6, 3, dither_color::transfer::srgb_to_linear(0.5)));
    let out = run(
        &registry,
        "halftone.ordered",
        &[("pattern", json!("bayer-16"))],
        &[Some(input), None, Some(Value::ThresholdMap(Arc::new(map)))],
    )
    .unwrap();
    let got = indices(&out[0]);
    for y in 0..3 {
        assert_eq!(got.row(y), [1, 0, 1, 0, 1, 0]);
    }
}

#[test]
fn thresholds_split_by_hand_or_by_histogram() {
    let registry = builtins();
    // Two clusters of tones, around 0.2 and 0.7 in sRGB.
    let plane = Plane::from_fn(32, 8, |x, y| {
        let base = if x < 16 { 0.2 } else { 0.7 };
        dither_color::transfer::srgb_to_linear(base + ((x + y) % 3) as f32 * 0.01)
    });
    let fixed = run(
        &registry,
        "halftone.threshold",
        &[("threshold", json!(0.1))],
        &[Some(gray(plane.clone())), None],
    )
    .unwrap();
    assert_eq!(used(&fixed[0]), BTreeSet::from([1]));
    let otsu = run(
        &registry,
        "halftone.threshold",
        &[("auto", json!(true))],
        &[Some(gray(plane)), None],
    )
    .unwrap();
    let got = indices(&otsu[0]);
    assert!(got.row(0)[..16].iter().all(|&i| i == 0) && got.row(0)[16..].iter().all(|&i| i == 1));
}

#[test]
fn adaptive_threshold_keeps_strokes_under_uneven_light() {
    let registry = builtins();
    let plane = Plane::from_fn(96, 32, |x, y| {
        let light = 0.15 + 0.8 * x as f32 / 95.0;
        if x % 12 < 2 && (4..28).contains(&y) {
            light * 0.3
        } else {
            light
        }
    });
    for method in ["mean", "sauvola", "bradley"] {
        let out = run(
            &registry,
            "halftone.adaptive_threshold",
            &[("method", json!(method)), ("radius", json!(6))],
            &[Some(gray(plane.clone())), None],
        )
        .unwrap();
        let got = indices(&out[0]);
        for x in [0usize, 48, 84] {
            assert_eq!(got.row(16)[x], 0, "{method}: stroke at {x}");
            assert_eq!(got.row(16)[x + 6], 1, "{method}: paper at {x}");
        }
    }
}

#[test]
fn mixing_nodes_use_many_colors_of_any_palette() {
    let registry = builtins();
    for (kind, params) in [
        ("halftone.yliluoma", vec![("algorithm", json!("1"))]),
        ("halftone.yliluoma", vec![("algorithm", json!("2"))]),
        ("halftone.knoll", vec![("multiplier", json!(0.8))]),
    ] {
        let mut params = params;
        params.push(("palette", json!("pico-8")));
        let out = run(&registry, kind, &params, &[Some(chart(48, 32)), None]).unwrap();
        assert!(used(&out[0]).len() > 8, "{kind} {params:?}");
    }
}

#[test]
fn pattern_cuts_a_strip_into_tiles() {
    let registry = builtins();
    // Three 2×2 tiles: dark, a diagonal, light.
    let strip = Plane::from_fn(6, 2, |x, y| match x / 2 {
        0 => 0.0,
        1 => f32::from(x % 2 == y % 2),
        _ => 1.0,
    });
    let out = run(
        &registry,
        "halftone.pattern",
        &[("count", json!(3)), ("feedback", json!("none"))],
        &[
            Some(gray(Plane::new(8, 4, dither_color::transfer::srgb_to_linear(0.5)))),
            None,
            Some(gray(strip.clone())),
        ],
    )
    .unwrap();
    let got = indices(&out[0]);
    for y in 0..4 {
        for x in 0..8 {
            assert_eq!(got.row(y)[x], u8::from(x % 2 == y as usize % 2), "{x},{y}");
        }
    }
    let wrong = run(
        &registry,
        "halftone.pattern",
        &[("count", json!(4))],
        &[Some(ramp(8, 4)), None, Some(gray(strip))],
    );
    assert!(wrong.is_err());
}

#[test]
fn channels_and_inks_make_their_own_palettes() {
    let registry = builtins();
    let out = run(
        &registry,
        "halftone.channels",
        &[
            ("levels_1", json!(3)),
            ("levels_2", json!(4)),
            ("levels_3", json!(2)),
            ("algorithm", json!("bayer-4")),
        ],
        &[Some(chart(32, 32))],
    )
    .unwrap();
    assert_eq!(palette_len(&out[0]), 24);
    assert!(used(&out[0]).len() > 12);
    let cmy = run(
        &registry,
        "halftone.channels",
        &[("model", json!("cmy"))],
        &[Some(chart(32, 32))],
    )
    .unwrap();
    assert_eq!(palette_len(&cmy[0]), 8);
    for (inks, overprint, colors) in [(1, true, 2), (2, true, 4), (2, false, 3), (3, true, 8)] {
        let out = run(
            &registry,
            "halftone.duotone",
            &[("inks", json!(inks)), ("overprint", json!(overprint))],
            &[Some(ramp(64, 8))],
        )
        .unwrap();
        assert_eq!(palette_len(&out[0]), colors, "{inks} inks");
    }
}

#[test]
fn custom_kernels_parse_and_bad_ones_fail() {
    let registry = builtins();
    let custom = run(
        &registry,
        "halftone.diffusion",
        &[
            ("kernel", json!("custom")),
            ("custom_kernel", json!("- * 7\n3 5 1\n/16")),
        ],
        &[Some(ramp(32, 16)), None],
    )
    .unwrap();
    let floyd = run(&registry, "halftone.diffusion", &[], &[Some(ramp(32, 16)), None]).unwrap();
    assert_eq!(indices(&custom[0]), indices(&floyd[0]));
    let bad = run(
        &registry,
        "halftone.diffusion",
        &[("kernel", json!("custom")), ("custom_kernel", json!("7 * 1"))],
        &[Some(ramp(32, 16)), None],
    );
    assert!(bad.is_err());
    for kernel in ["ostromoukhov", "zhou-fang", "riemersma"] {
        run(
            &registry,
            "halftone.diffusion",
            &[("kernel", json!(kernel))],
            &[Some(ramp(32, 16)), None],
        )
        .unwrap_or_else(|e| panic!("{kernel}: {e}"));
    }
    for modulation in ["blue-noise", "white-noise", "bayer", "edges"] {
        let out = run(
            &registry,
            "halftone.diffusion",
            &[("modulation", json!(modulation))],
            &[Some(ramp(32, 16)), None],
        )
        .unwrap();
        assert_ne!(indices(&out[0]), indices(&floyd[0]), "{modulation}");
    }
}

/// A gradient with fresh noise each frame, as a camera gives.
fn noisy_frame(frame: u32) -> Value {
    gray(Plane::from_fn(64, 32, |x, y| {
        let n = hash::to_unit(hash::coord(3, x, y, frame)) - 0.5;
        dither_color::transfer::srgb_to_linear((x as f32 / 63.0 + n * 0.03).clamp(0.0, 1.0))
    }))
}

/// Runs `kind` on `frames` in order with one context, so the node keeps its state, and returns the
/// mean flicker between consecutive frames.
fn mean_flicker(kind: &str, params: &[(&str, Json)], frames: &[Value]) -> f32 {
    let registry = builtins();
    let def = registry.latest(kind).unwrap();
    let params = def.meta().defaults(params);
    let cancel = CancelToken::new();
    let mut cx = EvalCx::standalone(&cancel, &NoAssets);
    cx.comp_size = (64, 32);
    let mut previous: Option<(Plane<f32>, Plane<u8>)> = None;
    let mut total = 0.0;
    for (frame, input) in frames.iter().enumerate() {
        cx.frame = frame as i64;
        let out = def.eval(&mut cx, &[Some(input.clone()), None], &params).unwrap();
        let plane = input.as_image().unwrap().color_planes()[0].clone();
        let result = indices(&out[0]).clone();
        if let Some((before, before_out)) = &previous {
            total += flicker(&[before], &[&plane], before_out, &result, 0.05);
        }
        previous = Some((plane, result));
    }
    total / (frames.len() - 1) as f32
}

#[test]
fn stateful_nodes_cut_flicker() {
    let frames: Vec<Value> = (0..6).map(noisy_frame).collect();
    let plain = mean_flicker("halftone.dither", &[], &frames);
    let held = mean_flicker("halftone.hysteresis", &[("margin", json!(0.3))], &frames);
    let stable = mean_flicker("halftone.stable_diffusion", &[("tolerance", json!(0.05))], &frames);
    assert!(held < plain * 0.5, "hysteresis {held} vs {plain}");
    assert!(stable < plain * 0.2, "stable {stable} vs {plain}");
    let ordered = mean_flicker("halftone.hysteresis", &[("algorithm", json!("bayer-8"))], &frames);
    let ordered_plain = mean_flicker("halftone.dither", &[("algorithm", json!("bayer-8"))], &frames);
    assert!(ordered < ordered_plain, "{ordered} vs {ordered_plain}");
    let registry = builtins();
    for kind in ["halftone.hysteresis", "halftone.stable_diffusion"] {
        let caps = registry.latest(kind).unwrap().meta().caps;
        assert!(matches!(caps.temporal, Temporal::Stateful { .. }), "{kind}");
    }
}

#[test]
fn stable_diffusion_starts_as_plain_diffusion() {
    let registry = builtins();
    let first = run(
        &registry,
        "halftone.stable_diffusion",
        &[],
        &[Some(noisy_frame(0)), None],
    )
    .unwrap();
    let plain = run(&registry, "halftone.dither", &[], &[Some(noisy_frame(0)), None]).unwrap();
    assert_eq!(indices(&first[0]), indices(&plain[0]));
}

/// Runs DBS on a gradient in a graph at `quality`, returning how many partial results it sent.
fn dbs_in_graph(quality: Quality) -> usize {
    let registry = builtins();
    let mut comp = Composition::new("main", 48, 32);
    comp.nodes.insert("src".into(), NodeInstance::new("source.gradient", 1));
    comp.nodes.insert(
        "dbs".into(),
        NodeInstance::new("halftone.dbs", 1).with("passes", json!(6)),
    );
    comp.edges.push(dither_graph::doc::Edge {
        from: PortRef::new("src", "image"),
        to: PortRef::new("dbs", "image"),
    });
    comp.outputs = vec![PortRef::new("dbs", "indexed")];
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project.check(&registry).unwrap();
    let seen = Mutex::new(0usize);
    let sink = |node: &str, value: &Value| {
        assert_eq!(node, "dbs");
        assert_eq!(value.size(), Some((48, 32)));
        *seen.lock().unwrap() += 1;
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
        target: Some(PortRef::new("dbs", "indexed")),
        time: Rational::ZERO,
        quality,
    };
    let done = evaluate(&project, &request, &env).unwrap();
    assert_eq!(done.value.size(), Some((48, 32)));
    seen.into_inner().unwrap()
}

#[test]
fn dbs_sends_partial_results_and_drafts_stop_early() {
    let full = dbs_in_graph(Quality::Preview);
    assert!(full >= 2, "{full} partial results");
    let draft = dbs_in_graph(Quality::Draft);
    assert!(draft < full && draft <= 1, "{draft} of {full}");
    let caps = builtins().latest("halftone.dbs").unwrap().meta().caps;
    assert!(caps.progressive);
}
