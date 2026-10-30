//! Cross-frame evaluation: document edits, cached outputs and state must agree.

use dither_base::CancelToken;
use dither_base::clock::NoClock;
use dither_graph::doc::Edge;
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, Evaluated, NoAssets, NodeInstance, ParamValue, PortRef, Project, Quality, Rational, Registry,
    Request, Signal, StateStore, evaluate,
};
use serde_json::json;

struct Harness {
    registry: Registry,
    cache: Cache,
    states: StateStore,
}

impl Harness {
    fn new() -> Self {
        Self {
            registry: dither_nodes::builtins(),
            cache: Cache::new(1 << 20),
            states: StateStore::default(),
        }
    }

    fn eval(&self, project: &Project, target: (&str, &str), time: Rational) -> Evaluated {
        evaluate(
            project,
            &Request {
                comp: "main".into(),
                target: Some(PortRef::new(target.0, target.1)),
                time,
                quality: Quality::Preview,
            },
            &Env {
                registry: &self.registry,
                cache: &self.cache,
                assets: &NoAssets,
                expressions: None,
                cancel: &CancelToken::never(),
                clock: &NoClock,
                states: Some(&self.states),
                partial: None,
            },
        )
        .unwrap()
    }
}

fn scalar(result: &Evaluated) -> f64 {
    match result.value.as_signal().expect("a signal") {
        Signal::Scalar(value) => *value,
        other => panic!("not a scalar: {other:?}"),
    }
}

fn project(nodes: &[(&str, NodeInstance)], edges: &[(&str, &str)]) -> Project {
    let mut comp = Composition::new("main", 4, 4);
    comp.fps = Rational::from_int(10);
    for (id, node) in nodes {
        comp.nodes.insert((*id).into(), node.clone());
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
    project
}

fn envelope() -> Project {
    project(
        &[
            ("source", NodeInstance::new("source.value", 1).with("value", json!(1.0))),
            (
                "envelope",
                NodeInstance::new("signal.envelope", 1)
                    .with("attack", json!(1.0))
                    .with("release", json!(1.0)),
            ),
            ("downstream", NodeInstance::new("signal.math", 1).with("b", json!(2.0))),
        ],
        &[("source.value", "envelope.signal"), ("envelope.value", "downstream.a")],
    )
}

fn node<'a>(project: &'a mut Project, id: &str) -> &'a mut NodeInstance {
    project.compositions.get_mut("main").unwrap().nodes.get_mut(id).unwrap()
}

#[test]
fn float_keyframes_survive_integer_json_endpoints() {
    let mut source = NodeInstance::new("source.value", 1);
    source.params.insert(
        "value".into(),
        serde_json::from_str(
            r#"{
        "keyed": [{"time":[0,1],"value":0}, {"time":[1,1],"value":1}]
    }"#,
        )
        .unwrap(),
    );
    let p = project(&[("source", source)], &[]);
    let h = Harness::new();
    assert_eq!(
        scalar(&h.eval(&p, ("source", "value"), Rational::new(1, 4).unwrap())),
        0.25
    );
}

#[test]
fn fps_changes_invalidate_frame_dependent_outputs() {
    let mut p = project(&[("time", NodeInstance::new("signal.time", 1))], &[]);
    let h = Harness::new();
    p.compositions.get_mut("main").unwrap().fps = Rational::from_int(24);
    assert_eq!(scalar(&h.eval(&p, ("time", "frame"), Rational::ONE)), 24.0);
    p.compositions.get_mut("main").unwrap().fps = Rational::from_int(30);
    assert_eq!(scalar(&h.eval(&p, ("time", "frame"), Rational::ONE)), 30.0);
}

#[test]
fn earlier_keyframes_invalidate_stateful_and_downstream_outputs() {
    let mut p = envelope();
    let keys = |start| {
        serde_json::from_value(json!({"keyed": [
            {"time": [0,1], "value": start, "interp": {"type":"step"}},
            {"time": [1,1], "value": 0.0}
        ]}))
        .unwrap()
    };
    node(&mut p, "source").params.insert("value".into(), keys(1.0));
    let h = Harness::new();
    let before = h.eval(&p, ("downstream", "value"), Rational::ONE);
    node(&mut p, "source").params.insert("value".into(), keys(0.5));
    let warm = h.eval(&p, ("downstream", "value"), Rational::ONE);
    let cold = Harness::new().eval(&p, ("downstream", "value"), Rational::ONE);
    assert!((scalar(&warm) - scalar(&cold)).abs() < 1e-12);
    assert!((scalar(&before) - scalar(&warm)).abs() > 0.1);
    assert_ne!(before.key, warm.key);
    // The same replay has the same history key, so pure downstream work still shares a cache.
    let repeated = h.eval(&p, ("downstream", "value"), Rational::ONE);
    assert_eq!(repeated.key, warm.key);
    assert!(repeated.timings.iter().any(|t| t.node == "downstream" && t.cached));
}

#[test]
fn sequential_state_is_rebuilt_after_parameter_edits() {
    let mut p = envelope();
    let h = Harness::new();
    h.eval(&p, ("envelope", "value"), Rational::ZERO);
    node(&mut p, "envelope")
        .params
        .insert("attack".into(), ParamValue::Const(json!(2.0)));
    let time = Rational::new(1, 10).unwrap();
    let warm = h.eval(&p, ("envelope", "value"), time);
    let cold = Harness::new().eval(&p, ("envelope", "value"), time);
    assert!((scalar(&warm) - scalar(&cold)).abs() < 1e-12);
    assert_eq!(warm.key, cold.key);
}

#[test]
fn continuous_and_bounded_histories_do_not_share_cached_outputs() {
    let mut p = envelope();
    node(&mut p, "envelope")
        .params
        .insert("attack".into(), ParamValue::Const(json!(10.0)));
    let h = Harness::new();
    let at = |frame| Rational::of_frame(frame, Rational::from_int(10));
    for frame in 0..100 {
        h.eval(&p, ("downstream", "value"), at(frame));
    }
    let continuous = h.eval(&p, ("downstream", "value"), at(100));
    assert!(!continuous.approximate);
    h.states.clear();
    let seek = h.eval(&p, ("downstream", "value"), at(100));
    let cold = Harness::new().eval(&p, ("downstream", "value"), at(100));
    assert!(seek.approximate);
    assert_eq!(seek.key, cold.key);
    assert!((scalar(&seek) - scalar(&cold)).abs() < 1e-12);
    assert!((scalar(&seek) - scalar(&continuous)).abs() > 0.01);
    assert_ne!(seek.key, continuous.key);
    assert!(h.eval(&p, ("downstream", "value"), at(101)).approximate);
    assert!(h.eval(&p, ("downstream", "value"), at(100)).approximate);
}
