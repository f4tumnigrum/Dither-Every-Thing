//! `signal.*`: through `dither_nodes::testing::run` at time 0, and through the evaluator for
//! values at other times, links into parameters and state carried between frames.

use std::sync::Arc;

use dither_base::CancelToken;
use dither_base::clock::NoClock;
use dither_graph::doc::Edge;
use dither_graph::eval::Env;
use dither_graph::param::ParamValue;
use dither_graph::{
    AudioFeatures, Cache, Composition, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Registry, Request,
    Signal, StateStore, Value, evaluate,
};
use dither_nodes::builtins;
use dither_nodes::testing::run;
use serde_json::json;

fn scalar(value: &Value) -> f64 {
    match value.as_signal() {
        Some(Signal::Scalar(v)) => *v,
        other => panic!("not a scalar: {other:?}"),
    }
}

fn vector(value: &Value) -> Vec<f64> {
    match value.as_signal() {
        Some(Signal::Vector(v)) => v.clone(),
        other => panic!("not a vector: {other:?}"),
    }
}

/// A project of one composition at 10 fps holding `nodes`, wired by `edges` (`from.port` to
/// `to.port`).
fn project(registry: &Registry, nodes: Vec<(&str, NodeInstance)>, edges: &[(&str, &str)]) -> Project {
    let mut comp = Composition::new("main", 16, 16);
    comp.fps = Rational::from_int(10);
    for (id, node) in nodes {
        comp.nodes.insert(id.into(), node);
    }
    for (from, to) in edges {
        let (a, ap) = from.split_once('.').unwrap();
        let (b, bp) = to.split_once('.').unwrap();
        comp.edges.push(Edge {
            from: PortRef::new(a, ap),
            to: PortRef::new(b, bp),
        });
    }
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project.check(registry).unwrap();
    project
}

/// Evaluates `target` at each of `frames` in order, sharing one cache and state store.
fn frames(
    registry: &Registry,
    project: &Project,
    target: (&str, &str),
    frames: impl IntoIterator<Item = i64>,
) -> Vec<f64> {
    let cache = Cache::new(16 << 20);
    let cancel = CancelToken::new();
    let states = StateStore::default();
    let env = Env {
        registry,
        cache: &cache,
        assets: &NoAssets,
        expressions: None,
        cancel: &cancel,
        clock: &NoClock,
        states: Some(&states),
        partial: None,
    };
    frames
        .into_iter()
        .map(|frame| {
            let request = Request {
                comp: "main".into(),
                target: Some(PortRef::new(target.0, target.1)),
                time: Rational::of_frame(frame, Rational::from_int(10)),
                quality: Quality::Preview,
            };
            scalar(&evaluate(project, &request, &env).unwrap().value)
        })
        .collect()
}

#[test]
fn lfo_values_at_known_times() {
    let r = builtins();
    let at_zero = run(&r, "signal.lfo", &[("phase", json!(0.25))], &[]).unwrap();
    assert!((scalar(&at_zero[0]) - 1.0).abs() < 1e-12);

    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // 2 Hz at 10 fps: a quarter cycle every 1.25 frames, so frames 0..5 step by 0.2 cycles.
    let sine = project(
        &r,
        vec![(
            "lfo",
            NodeInstance::new("signal.lfo", 1)
                .with("rate", json!(2.0))
                .with("amplitude", json!(1.0))
                .with("offset", json!(0.0)),
        )],
        &[],
    );
    let values = frames(&r, &sine, ("lfo", "value"), 0..5);
    for (i, v) in values.iter().enumerate() {
        let expected = (std::f64::consts::TAU * 0.2 * i as f64).sin();
        assert!(close(*v, expected), "frame {i}: {v}");
    }
    let wave = |shape: &str, rate: f64| {
        let p = project(
            &r,
            vec![(
                "lfo",
                NodeInstance::new("signal.lfo", 1)
                    .with("shape", json!(shape))
                    .with("rate", json!(rate))
                    .with("amplitude", json!(2.0))
                    .with("offset", json!(1.0)),
            )],
            &[],
        );
        frames(&r, &p, ("lfo", "value"), 0..5)
    };
    // 1 Hz, frames at 0, 0.1, … 0.4 cycles; offset 1 and amplitude 2.
    let tri = wave("triangle", 1.0);
    for (got, want) in tri.iter().zip([0.0, 0.4, 0.8, 0.8, 0.4]) {
        assert!(close(*got, 1.0 + 2.0 * want), "{tri:?}");
    }
    let saw = wave("saw", 1.0);
    for (got, want) in saw.iter().zip([-1.0, -0.8, -0.6, -0.4, -0.2]) {
        assert!(close(*got, 1.0 + 2.0 * want), "{saw:?}");
    }
    let square = wave("square", 1.0);
    assert_eq!(square, [3.0, 3.0, 3.0, 3.0, 3.0]);
    let square = wave("square", 2.0);
    assert_eq!(square, [3.0, 3.0, 3.0, -1.0, -1.0]);
    let random = wave("smooth_random", 1.0);
    assert!(random.windows(2).all(|w| (w[1] - w[0]).abs() < 1.0), "{random:?}");
}

#[test]
fn signals_link_into_parameters() {
    let r = builtins();
    let mut project = project(
        &r,
        vec![
            (
                "lfo",
                NodeInstance::new("signal.lfo", 1)
                    .with("shape", json!("saw"))
                    .with("offset", json!(0.0))
                    .with("amplitude", json!(1.0)),
            ),
            ("value", NodeInstance::new("source.value", 1)),
        ],
        &[],
    );
    let node = project
        .compositions
        .get_mut("main")
        .unwrap()
        .nodes
        .get_mut("value")
        .unwrap();
    node.params
        .insert("value".into(), ParamValue::Link(PortRef::new("lfo", "value")));
    let values = frames(&r, &project, ("value", "value"), [0, 5]);
    assert!((values[0] + 1.0).abs() < 1e-9 && values[1].abs() < 1e-9, "{values:?}");
}

#[test]
fn noise_is_seeded_and_smooth() {
    let r = builtins();
    let a = run(&r, "signal.noise", &[("seed", json!(1))], &[]).unwrap();
    let b = run(&r, "signal.noise", &[("seed", json!(1))], &[]).unwrap();
    assert_eq!(scalar(&a[0]), scalar(&b[0]));
    let many = run(&r, "signal.noise", &[("channels", json!(3))], &[]).unwrap();
    assert_eq!(vector(&many[0]).len(), 3);
    let p = project(
        &r,
        vec![("noise", NodeInstance::new("signal.noise", 1).with("seed", json!(7)))],
        &[],
    );
    let values = frames(&r, &p, ("noise", "value"), 0..40);
    assert!(values.iter().all(|v| (-0.01..=1.01).contains(v)), "{values:?}");
    assert!(values.windows(2).all(|w| (w[1] - w[0]).abs() < 0.25), "{values:?}");
    let distinct: std::collections::BTreeSet<u64> = values.iter().map(|v| v.to_bits()).collect();
    assert!(distinct.len() > 30);
}

#[test]
fn time_and_math() {
    let r = builtins();
    let p = project(
        &r,
        vec![("time", NodeInstance::new("signal.time", 1).with("loop", json!(0.25)))],
        &[],
    );
    let seconds = frames(&r, &p, ("time", "seconds"), [0, 1, 2, 3]);
    for (got, want) in seconds.iter().zip([0.0, 0.1, 0.2, 0.05]) {
        assert!((got - want).abs() < 1e-9, "{seconds:?}");
    }
    let frame = frames(&r, &p, ("time", "frame"), [2]);
    assert_eq!(frame, [2.0]);

    let math = |op: &str, extra: &[(&str, serde_json::Value)], a: Signal| {
        let mut params = vec![("op", json!(op)), ("b", json!(4.0))];
        params.extend(extra.iter().cloned());
        run(&r, "signal.math", &params, &[Some(Value::Signal(a)), None]).unwrap()[0].clone()
    };
    assert_eq!(scalar(&math("add", &[], Signal::Scalar(1.5))), 5.5);
    assert_eq!(scalar(&math("multiply", &[], Signal::Scalar(1.5))), 6.0);
    assert_eq!(
        vector(&math("multiply", &[], Signal::Vector(vec![1.0, 2.0]))),
        [4.0, 8.0]
    );
    let mapped = math(
        "map",
        &[
            ("in_min", json!(-1.0)),
            ("in_max", json!(1.0)),
            ("out_min", json!(0.0)),
            ("out_max", json!(10.0)),
        ],
        Signal::Scalar(0.5),
    );
    assert_eq!(scalar(&mapped), 7.5);
    assert_eq!(scalar(&math("clamp", &[], Signal::Scalar(1.5))), 1.0);
    assert_eq!(scalar(&math("smoothstep", &[], Signal::Scalar(0.5))), 0.5);
    assert_eq!(scalar(&math("smoothstep", &[], Signal::Scalar(0.25))), 0.156_25);
    let color = math("multiply", &[("b", json!(0.5))], Signal::Color([1.0, 0.5, 0.0]));
    assert_eq!(color.as_signal(), Some(&Signal::Color([0.5, 0.25, 0.0])));
    let mismatch = run(
        &r,
        "signal.math",
        &[],
        &[
            Some(Value::Signal(Signal::Vector(vec![1.0, 2.0]))),
            Some(Value::Signal(Signal::Vector(vec![1.0; 3]))),
        ],
    );
    assert!(mismatch.is_err());
}

#[test]
fn audio_features_from_a_port() {
    let r = builtins();
    let features = Value::AudioFeatures(Arc::new(AudioFeatures {
        rms: 0.25,
        bands: vec![0.1, 0.6, 0.3],
        onset: true,
    }));
    let get =
        |params: &[(&str, serde_json::Value)]| run(&r, "signal.audio", params, &[Some(features.clone())]).unwrap();
    assert_eq!(scalar(&get(&[("gain", json!(2.0))])[0]), 0.5);
    assert!((scalar(&get(&[("feature", json!("band")), ("band", json!(1))])[0]) - 0.6).abs() < 1e-7);
    assert_eq!(vector(&get(&[("feature", json!("bands"))])[0]).len(), 3);
    assert_eq!(scalar(&get(&[("feature", json!("onset"))])[0]), 1.0);
    // Without the port it reads the asset, and there is none.
    assert!(run(&r, "signal.audio", &[], &[None]).is_err());
}

#[test]
fn the_envelope_rises_and_decays_at_its_rates() {
    let r = builtins();
    // A square wave at 0.5 Hz with 10 fps: 1 for frames 0–9, 0 for 10–19.
    let p = project(
        &r,
        vec![
            (
                "gate",
                NodeInstance::new("signal.lfo", 1)
                    .with("shape", json!("square"))
                    .with("rate", json!(0.5)),
            ),
            (
                "env",
                NodeInstance::new("signal.envelope", 1)
                    .with("attack", json!(0.2))
                    .with("release", json!(0.5)),
            ),
        ],
        &[("gate.value", "env.signal")],
    );
    let values = frames(&r, &p, ("env", "value"), 0..20);
    // Each frame covers 1 − e^(−dt/τ) of the way: dt = 0.1 s.
    let rise = 1.0 - (-0.1f64 / 0.2).exp();
    let fall = 1.0 - (-0.1f64 / 0.5).exp();
    let mut level = 0.0;
    for (frame, got) in values.iter().enumerate() {
        let target = if frame < 10 { 1.0 } else { 0.0 };
        level += (target - level) * if target > level { rise } else { fall };
        assert!((got - level).abs() < 1e-9, "frame {frame}: {got} not {level}");
    }
    // Two attack times in, it has covered 1 − e⁻² of the step; one release time after the peak, it
    // has lost 63 % of it.
    assert!((values[3] - (1.0 - (-2.0f64).exp())).abs() < 1e-9, "{values:?}");
    assert!((values[14] - values[9] * (-1.0f64).exp()).abs() < 1e-9);

    // Seeking replays the preroll, so frame 14 comes out the same evaluated on its own.
    let alone = frames(&r, &p, ("env", "value"), [14]);
    assert!((alone[0] - values[14]).abs() < 1e-9);
}
