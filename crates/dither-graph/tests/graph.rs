use std::sync::Arc;

use dither_base::CancelToken;
use dither_base::clock::NoClock;
use dither_graph::doc::{DocError, DocOp, migrate};
use dither_graph::eval::Env;
use dither_graph::node::{EvalCx, NodeError, scalar};
use dither_graph::param::{Interp, Keyframe};
use dither_graph::{
    Cache, Capabilities, Composition, Coordinator, Effect, EvalError, Msg, NoAssets, NodeDef, NodeInstance, NodeMeta,
    ParamSpec, ParamValue, Params, PortRef, PortType, Project, Rational, Registry, Request, Signal, StateStore, Value,
    ViewSpec, evaluate,
};
use serde_json::json;

struct Constant(NodeMeta);
struct Add(NodeMeta);
struct Counter(NodeMeta);
struct Boom(NodeMeta);
struct Twice(NodeMeta, u32);

fn number(v: f64) -> Vec<Value> {
    vec![Value::Signal(Signal::Scalar(v))]
}

impl NodeDef for Constant {
    fn meta(&self) -> &NodeMeta {
        &self.0
    }
    fn eval(&self, _: &mut EvalCx<'_>, _: &[Option<Value>], p: &Params) -> Result<Vec<Value>, NodeError> {
        Ok(number(p.f64("value")))
    }
}

impl NodeDef for Add {
    fn meta(&self) -> &NodeMeta {
        &self.0
    }
    fn eval(&self, _: &mut EvalCx<'_>, inputs: &[Option<Value>], _: &Params) -> Result<Vec<Value>, NodeError> {
        Ok(number(scalar(inputs, 0, 0.0) + scalar(inputs, 1, 0.0)))
    }
}

/// Counts the frames it has seen since its state began.
impl NodeDef for Counter {
    fn meta(&self) -> &NodeMeta {
        &self.0
    }
    fn eval(&self, cx: &mut EvalCx<'_>, _: &[Option<Value>], _: &Params) -> Result<Vec<Value>, NodeError> {
        let count: &mut u32 = cx.state();
        *count += 1;
        Ok(number(f64::from(*count)))
    }
}

impl NodeDef for Boom {
    fn meta(&self) -> &NodeMeta {
        &self.0
    }
    fn eval(&self, _: &mut EvalCx<'_>, _: &[Option<Value>], _: &Params) -> Result<Vec<Value>, NodeError> {
        panic!("kaboom")
    }
}

impl NodeDef for Twice {
    fn meta(&self) -> &NodeMeta {
        &self.0
    }
    fn eval(&self, _: &mut EvalCx<'_>, inputs: &[Option<Value>], p: &Params) -> Result<Vec<Value>, NodeError> {
        Ok(number(scalar(inputs, 0, 0.0) * p.f64("factor") * f64::from(self.1)))
    }
    fn migrate(&self, from: u32, params: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        // Version 1 called the factor "k".
        if from == 1
            && let Some(k) = params.remove("k")
        {
            params.insert("factor".into(), k);
        }
        Ok(())
    }
}

fn registry() -> Registry {
    let mut r = Registry::new();
    r.register(Constant(
        NodeMeta::new("test.constant", 1, "Constant")
            .output("out", "Out", PortType::Signal)
            .param(ParamSpec::float("value", "Value", 0.0, -1e9, 1e9)),
    ))
    .unwrap();
    r.register(Add(NodeMeta::new("test.add", 1, "Add")
        .input("a", "A", PortType::Signal)
        .optional_input("b", "B", PortType::Signal)
        .output("out", "Out", PortType::Signal)))
        .unwrap();
    r.register(Counter(
        NodeMeta::new("test.counter", 1, "Counter")
            .output("out", "Out", PortType::Signal)
            .caps(Capabilities::POINTWISE.stateful(3)),
    ))
    .unwrap();
    r.register(Boom(NodeMeta::new("test.boom", 1, "Boom").output(
        "out",
        "Out",
        PortType::Signal,
    )))
    .unwrap();
    r.register(Twice(
        NodeMeta::new("test.twice", 2, "Twice")
            .input("in", "In", PortType::Signal)
            .output("out", "Out", PortType::Signal)
            .param(ParamSpec::float("factor", "Factor", 2.0, 0.0, 100.0)),
        1,
    ))
    .unwrap();
    r.register(Twice(
        NodeMeta::new("test.mask", 1, "Mask")
            .input("in", "In", PortType::Mask)
            .output("out", "Out", PortType::Signal)
            .param(ParamSpec::float("factor", "Factor", 2.0, 0.0, 100.0)),
        1,
    ))
    .unwrap();
    r
}

/// `a = 2`, `b = 3`, `sum = a + b`.
fn project() -> Project {
    let mut comp = Composition::new("main", 64, 48);
    comp.nodes.insert(
        "a".into(),
        NodeInstance::new("test.constant", 1).with("value", json!(2.0)),
    );
    comp.nodes.insert(
        "b".into(),
        NodeInstance::new("test.constant", 1).with("value", json!(3.0)),
    );
    comp.nodes.insert("sum".into(), NodeInstance::new("test.add", 1));
    comp.edges = vec![
        dither_graph::doc::Edge {
            from: PortRef::new("a", "out"),
            to: PortRef::new("sum", "a"),
        },
        dither_graph::doc::Edge {
            from: PortRef::new("b", "out"),
            to: PortRef::new("sum", "b"),
        },
    ];
    comp.outputs = vec![PortRef::new("sum", "out")];
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project
}

struct Harness {
    registry: Registry,
    cache: Cache,
    states: StateStore,
    cancel: CancelToken,
}

impl Harness {
    fn new() -> Self {
        Self {
            registry: registry(),
            cache: Cache::new(1 << 20),
            states: StateStore::default(),
            cancel: CancelToken::new(),
        }
    }

    fn eval_at(&self, project: &Project, time: Rational) -> Result<dither_graph::Evaluated, EvalError> {
        let env = Env {
            registry: &self.registry,
            cache: &self.cache,
            assets: &NoAssets,
            expressions: None,
            cancel: &self.cancel,
            clock: &NoClock,
            states: Some(&self.states),
            partial: None,
        };
        let request = Request {
            comp: "main".into(),
            target: None,
            time,
            quality: dither_graph::Quality::Preview,
        };
        evaluate(project, &request, &env)
    }

    fn eval(&self, project: &Project) -> Result<dither_graph::Evaluated, EvalError> {
        self.eval_at(project, Rational::ZERO)
    }
}

fn scalar_of(v: &Value) -> f64 {
    match v {
        Value::Signal(Signal::Scalar(s)) => *s,
        other => panic!("not a scalar: {other:?}"),
    }
}

fn set(project: &mut Project, registry: &Registry, node: &str, param: &str, value: ParamValue) {
    project
        .apply(
            DocOp::SetParam {
                comp: "main".into(),
                node: node.into(),
                param: param.into(),
                value,
            },
            registry,
        )
        .unwrap();
}

#[test]
fn evaluates_and_reuses_unchanged_nodes() {
    let h = Harness::new();
    let mut project = project();
    let first = h.eval(&project).unwrap();
    assert_eq!(scalar_of(&first.value), 5.0);
    assert!(first.timings.iter().all(|t| !t.cached));
    assert!(!first.time_varying);

    let again = h.eval(&project).unwrap();
    assert!(again.timings.iter().all(|t| t.cached));

    set(&mut project, &h.registry, "a", "value", ParamValue::Const(json!(10.0)));
    let changed = h.eval(&project).unwrap();
    assert_eq!(scalar_of(&changed.value), 13.0);
    let cached: Vec<(&str, bool)> = changed.timings.iter().map(|t| (t.node.as_str(), t.cached)).collect();
    assert_eq!(cached, [("a", false), ("b", true), ("sum", false)]);
}

#[test]
fn keyframes_make_results_vary_with_time() {
    let h = Harness::new();
    let mut project = project();
    let keys = vec![
        Keyframe {
            time: Rational::ZERO,
            value: json!(0.0),
            interp: Interp::Linear,
        },
        Keyframe {
            time: Rational::from_int(1),
            value: json!(10.0),
            interp: Interp::Linear,
        },
    ];
    set(&mut project, &h.registry, "a", "value", ParamValue::Keyed(keys));
    let half = h.eval_at(&project, Rational::new(1, 2).unwrap()).unwrap();
    assert_eq!(scalar_of(&half.value), 8.0);
    assert!(half.time_varying);
    let end = h.eval_at(&project, Rational::from_int(1)).unwrap();
    assert_eq!(scalar_of(&end.value), 13.0);
    // b never changed with time, so it stays cached across times.
    assert!(end.timings.iter().any(|t| t.node == "b" && t.cached));
}

#[test]
fn links_drive_parameters_from_signals() {
    let h = Harness::new();
    let mut project = project();
    set(
        &mut project,
        &h.registry,
        "a",
        "value",
        ParamValue::Link(PortRef::new("b", "out")),
    );
    assert_eq!(scalar_of(&h.eval(&project).unwrap().value), 6.0);
}

#[test]
fn a_panicking_node_fails_alone() {
    let h = Harness::new();
    let mut project = project();
    let ops = vec![
        DocOp::AddNode {
            comp: "main".into(),
            id: "boom".into(),
            node: NodeInstance::new("test.boom", 1),
        },
        DocOp::Connect {
            comp: "main".into(),
            from: PortRef::new("boom", "out"),
            to: PortRef::new("sum", "b"),
        },
    ];
    project.apply_all(ops, &h.registry).unwrap();
    let error = h.eval(&project).unwrap_err();
    assert_eq!(
        error,
        EvalError::Panic {
            node: "boom".into(),
            message: "kaboom".into()
        }
    );
    assert_eq!(error.node(), Some("boom"));
    // The engine goes on: the other branch still evaluates.
    project
        .apply(
            DocOp::Disconnect {
                comp: "main".into(),
                to: PortRef::new("sum", "b"),
            },
            &h.registry,
        )
        .unwrap();
    assert_eq!(scalar_of(&h.eval(&project).unwrap().value), 2.0);
}

#[test]
fn bad_edits_are_refused_whole() {
    let registry = registry();
    let mut project = project();
    let before = project.clone();
    let cycle = vec![
        DocOp::AddNode {
            comp: "main".into(),
            id: "loop".into(),
            node: NodeInstance::new("test.add", 1),
        },
        DocOp::Connect {
            comp: "main".into(),
            from: PortRef::new("sum", "out"),
            to: PortRef::new("loop", "a"),
        },
        DocOp::Connect {
            comp: "main".into(),
            from: PortRef::new("loop", "out"),
            to: PortRef::new("a", "nope"),
        },
    ];
    let (at, error) = project.apply_all(cycle, &registry).unwrap_err();
    assert_eq!(at, 2);
    assert!(matches!(error, DocError::NoPort { .. }));
    assert_eq!(project, before);

    let mut project = project.clone();
    project
        .apply(
            DocOp::AddNode {
                comp: "main".into(),
                id: "loop".into(),
                node: NodeInstance::new("test.add", 1),
            },
            &registry,
        )
        .unwrap();
    project
        .apply(
            DocOp::Connect {
                comp: "main".into(),
                from: PortRef::new("sum", "out"),
                to: PortRef::new("loop", "a"),
            },
            &registry,
        )
        .unwrap();
    let cycle = DocOp::Connect {
        comp: "main".into(),
        from: PortRef::new("loop", "out"),
        to: PortRef::new("sum", "b"),
    };
    assert_eq!(project.apply(cycle, &registry), Err(DocError::Cycle));

    project
        .apply(
            DocOp::AddNode {
                comp: "main".into(),
                id: "m".into(),
                node: NodeInstance::new("test.mask", 1),
            },
            &registry,
        )
        .unwrap();
    let mismatch = DocOp::Connect {
        comp: "main".into(),
        from: PortRef::new("a", "out"),
        to: PortRef::new("m", "in"),
    };
    assert!(matches!(
        project.apply(mismatch, &registry),
        Err(DocError::TypeMismatch { .. })
    ));
    let bad_value = DocOp::SetParam {
        comp: "main".into(),
        node: "a".into(),
        param: "value".into(),
        value: ParamValue::Const(json!("high")),
    };
    assert!(matches!(
        project.apply(bad_value, &registry),
        Err(DocError::Param { .. })
    ));
}

#[test]
fn stateful_nodes_continue_and_replay_after_seeks() {
    let h = Harness::new();
    let mut project = project();
    project
        .apply(
            DocOp::AddNode {
                comp: "main".into(),
                id: "count".into(),
                node: NodeInstance::new("test.counter", 1),
            },
            &h.registry,
        )
        .unwrap();
    project
        .apply(
            DocOp::SetOutputs {
                comp: "main".into(),
                outputs: vec![PortRef::new("count", "out")],
            },
            &h.registry,
        )
        .unwrap();
    let fps = Rational::from_int(30);
    let at = |frame| Rational::of_frame(frame, fps);
    // Played in order, the state carries over.
    let counts: Vec<f64> = (0..4)
        .map(|f| scalar_of(&h.eval_at(&project, at(f)).unwrap().value))
        .collect();
    assert_eq!(counts, [1.0, 2.0, 3.0, 4.0]);
    // A seek replays the three preroll frames first, then marks the frame approximate since earlier
    // history is lost.
    let seek = h.eval_at(&project, at(20)).unwrap();
    assert_eq!(scalar_of(&seek.value), 4.0);
    assert!(seek.approximate);
}

#[test]
fn bypass_passes_the_input_through() {
    let h = Harness::new();
    let mut project = project();
    project
        .apply(
            DocOp::AddNode {
                comp: "main".into(),
                id: "x2".into(),
                node: NodeInstance::new("test.twice", 2),
            },
            &h.registry,
        )
        .unwrap();
    for op in [
        DocOp::Connect {
            comp: "main".into(),
            from: PortRef::new("sum", "out"),
            to: PortRef::new("x2", "in"),
        },
        DocOp::SetOutputs {
            comp: "main".into(),
            outputs: vec![PortRef::new("x2", "out")],
        },
    ] {
        project.apply(op, &h.registry).unwrap();
    }
    assert_eq!(scalar_of(&h.eval(&project).unwrap().value), 10.0);
    project
        .apply(
            DocOp::SetBypass {
                comp: "main".into(),
                node: "x2".into(),
                bypass: true,
            },
            &h.registry,
        )
        .unwrap();
    assert_eq!(scalar_of(&h.eval(&project).unwrap().value), 5.0);
}

#[test]
fn old_projects_migrate_and_round_trip() {
    let registry = registry();
    let saved = json!({
        "schema_version": 1,
        "compositions": {
            "main": {
                "name": "main", "width": 8, "height": 8, "fps": [30, 1], "duration": [1, 1],
                "nodes": {
                    "a": { "kind": "test.constant", "version": 1, "params": { "value": { "const": 4 } } },
                    "t": { "kind": "test.twice", "version": 1, "params": { "k": { "const": 3 } } }
                },
                "edges": [ { "from": { "node": "a", "port": "out" }, "to": { "node": "t", "port": "in" } } ],
                "outputs": [ { "node": "t", "port": "out" } ]
            }
        }
    });
    let project = migrate(saved, &registry).unwrap();
    let t = &project.compositions["main"].nodes["t"];
    assert_eq!(t.version, 2);
    assert_eq!(t.params["factor"], ParamValue::Const(json!(3)));
    assert!(!t.params.contains_key("k"), "the renamed parameter is gone");

    let text = serde_json::to_string(&project).unwrap();
    let back = migrate(serde_json::from_str(&text).unwrap(), &registry).unwrap();
    assert_eq!(back, project);
    assert!(migrate(json!({ "schema_version": 99 }), &registry).is_err());
}

#[test]
fn the_coordinator_coalesces_edits_and_drops_stale_results() {
    let h = Harness::new();
    let mut coord = Coordinator::new(Arc::new(registry()));
    let start = |effects: Vec<Effect>| -> Vec<dither_graph::Job> {
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::Start(job) => Some(job),
                _ => None,
            })
            .collect()
    };
    let run = |job: &dither_graph::Job| {
        let env = Env {
            registry: &h.registry,
            cache: &h.cache,
            assets: &NoAssets,
            expressions: None,
            cancel: &job.cancel,
            clock: &NoClock,
            states: None,
            partial: None,
        };
        Msg::Done {
            view: job.view,
            generation: job.generation,
            result: Box::new(evaluate(&job.project, &job.request, &env)),
        }
    };

    assert!(
        start(coord.handle(Msg::DocSet {
            rev: 1,
            project: Box::new(project()),
        }))
        .is_empty()
    );
    let jobs = start(coord.handle(Msg::ViewOpen {
        view: 1,
        spec: ViewSpec {
            comp: "main".into(),
            target: None,
            time: Rational::ZERO,
            quality: dither_graph::Quality::Preview,
        },
    }));
    assert_eq!(jobs.len(), 1);

    // An edit while the job runs waits for it.
    let patch = |rev: u64, value: f64| Msg::DocPatch {
        rev,
        ops: vec![DocOp::SetParam {
            comp: "main".into(),
            node: "a".into(),
            param: "value".into(),
            value: ParamValue::Const(json!(value)),
        }],
    };
    assert!(start(coord.handle(patch(2, 7.0))).is_empty());
    assert!(start(coord.handle(patch(3, 8.0))).is_empty());
    let effects = coord.handle(run(&jobs[0]));
    let frame = effects.iter().find_map(|e| match e {
        Effect::Frame { rev, evaluated, .. } => Some((*rev, scalar_of(&evaluated.value))),
        _ => None,
    });
    assert_eq!(frame, Some((1, 5.0)));
    let next = start(effects);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].rev, 3);
    let effects = coord.handle(run(&next[0]));
    assert!(effects.iter().any(|e| matches!(e, Effect::Frame { rev: 3, .. })));

    // Moving the view cancels the running job; its late result is dropped.
    let a = start(coord.handle(Msg::ViewOpen {
        view: 1,
        spec: ViewSpec {
            comp: "main".into(),
            target: Some(PortRef::new("a", "out")),
            time: Rational::ZERO,
            quality: dither_graph::Quality::Preview,
        },
    }));
    let b = start(coord.handle(Msg::ViewOpen {
        view: 1,
        spec: ViewSpec {
            comp: "main".into(),
            target: Some(PortRef::new("b", "out")),
            time: Rational::ZERO,
            quality: dither_graph::Quality::Preview,
        },
    }));
    assert!(a[0].cancel.is_cancelled());
    assert!(coord.handle(run(&a[0])).is_empty());
    let shown = coord.handle(run(&b[0]));
    assert!(
        shown
            .iter()
            .any(|e| matches!(e, Effect::Frame { evaluated, .. } if (scalar_of(&evaluated.value) - 3.0).abs() < 1e-12))
    );

    // Stale or bad revisions are refused.
    assert!(matches!(coord.handle(patch(2, 1.0))[0], Effect::Rejected { .. }));
}
