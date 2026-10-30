//! Demand-driven evaluation: a view or export asks for one port at one time, and only the nodes
//! it needs run, each at most once, results shared through the cache.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use dither_base::clock::Clock;
use dither_base::{CancelToken, hash};
use dither_color::Palette;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::cache::{Cache, Key, KeyBuilder, Outputs};
use crate::doc::{CompId, Composition, NodeId, PortRef, Project};
use crate::node::{Assets, Determinism, EvalCx, ExprVars, Expressions, NodeError, Quality, State, StateSlot, Temporal};
use crate::overrides::Edits;
use crate::param::{ParamKind, ParamSpec, ParamValue, Params};
use crate::{Rational, Registry, Value};

/// What to compute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub comp: CompId,
    /// A node output; the composition's first output when `None`.
    #[serde(default)]
    pub target: Option<PortRef>,
    #[serde(default)]
    pub time: Rational,
    #[serde(default)]
    pub quality: Quality,
}

/// A node's state, the document it belongs to and the dependencies actually replayed into it.
struct History {
    version: Key,
    key: Key,
    approximate: bool,
    state: Option<State>,
}

impl History {
    fn advance(&mut self, time: Rational, inputs: &[Option<Key>], params: &str, assets: &[u128]) {
        let mut key = KeyBuilder::new("history-frame");
        key.key(self.key)
            .u64(time.num() as u64)
            .u64(time.den() as u64)
            .str(params);
        for input in inputs {
            match input {
                Some(input) => {
                    key.key(*input);
                }
                None => {
                    key.str("-");
                }
            }
        }
        for hash in assets {
            key.bytes(&hash.to_le_bytes());
        }
        self.key = key.finish();
    }
}

/// A node's history and the time it was left at.
type Stored = (Rational, History);

/// State that stateful nodes carry between frames, per composition and node.
#[derive(Default)]
pub struct StateStore {
    states: Mutex<HashMap<(CompId, NodeId), Stored>>,
}

impl StateStore {
    pub fn clear(&self) {
        self.states.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn take(&self, comp: &str, node: &str) -> Option<Stored> {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(comp.to_owned(), node.to_owned()))
    }

    fn put(&self, comp: &str, node: &str, time: Rational, history: History) {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((comp.to_owned(), node.to_owned()), (time, history));
    }
}

/// Receives intermediate results of progressive nodes: `(node, value)`.
pub type PartialSink<'a> = &'a (dyn Fn(&str, &Value) + Sync);

/// Where evaluation gets its node types, cache, assets and hooks.
pub struct Env<'a> {
    pub registry: &'a Registry,
    pub cache: &'a Cache,
    pub assets: &'a dyn Assets,
    pub expressions: Option<&'a dyn Expressions>,
    pub cancel: &'a CancelToken,
    pub clock: &'a dyn Clock,
    pub states: Option<&'a StateStore>,
    pub partial: Option<PartialSink<'a>>,
}

/// One node's share of an evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeTiming {
    pub node: NodeId,
    pub kind: String,
    pub ms: f64,
    pub cached: bool,
}

#[derive(Debug, Clone)]
pub struct Evaluated {
    pub target: PortRef,
    pub value: Value,
    /// The key of the node that made `value`.
    pub key: Key,
    /// Whether the result changes with time, so a later frame needs a new evaluation.
    pub time_varying: bool,
    /// In the order the nodes finished.
    pub timings: Vec<NodeTiming>,
    /// Set when a stateful node could not replay enough frames after a seek.
    pub approximate: bool,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EvalError {
    #[error("cancelled")]
    Cancelled,
    #[error("no composition {comp:?}")]
    NoComposition { comp: String },
    #[error("the composition has no output to show")]
    NoOutput,
    #[error("no node {node:?}")]
    NoNode { node: String },
    #[error("node {node:?} is a {kind} version {version}, which this engine does not have")]
    UnknownKind { node: String, kind: String, version: u32 },
    #[error("node {node:?} has no port {port:?}")]
    NoPort { node: String, port: String },
    #[error("{node}: input {port:?} is not connected")]
    MissingInput { node: String, port: String },
    #[error("{node}: parameter {param:?}: {message}")]
    Param {
        node: String,
        param: String,
        message: String,
    },
    #[error("{node}: {message}")]
    Node { node: String, message: String },
    #[error("{node} crashed: {message}")]
    Panic { node: String, message: String },
    #[error("the graph has a cycle through {node:?}")]
    Cycle { node: String },
}

impl EvalError {
    /// The node to mark in the UI, if one is to blame.
    pub fn node(&self) -> Option<&str> {
        match self {
            Self::NoNode { node }
            | Self::UnknownKind { node, .. }
            | Self::NoPort { node, .. }
            | Self::MissingInput { node, .. }
            | Self::Param { node, .. }
            | Self::Node { node, .. }
            | Self::Panic { node, .. }
            | Self::Cycle { node } => Some(node),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Done {
    outputs: Outputs,
    key: Key,
    varies: bool,
}

struct Run<'a> {
    project: &'a Project,
    comp_id: &'a str,
    comp: &'a Composition,
    env: &'a Env<'a>,
    quality: Quality,
    memo: HashMap<(NodeId, Rational), Done>,
    active: HashSet<(NodeId, Rational)>,
    timings: Vec<NodeTiming>,
    approximate: bool,
    history_version: Option<Key>,
}

/// Computes `request.target` of `project` at `request.time`.
pub fn evaluate(project: &Project, request: &Request, env: &Env<'_>) -> Result<Evaluated, EvalError> {
    let comp = project
        .compositions
        .get(&request.comp)
        .ok_or_else(|| EvalError::NoComposition {
            comp: request.comp.clone(),
        })?;
    let target = match &request.target {
        Some(t) => t.clone(),
        None => comp.outputs.first().cloned().ok_or(EvalError::NoOutput)?,
    };
    let mut run = Run {
        project,
        comp_id: &request.comp,
        comp,
        env,
        quality: request.quality,
        memo: HashMap::new(),
        active: HashSet::new(),
        timings: Vec::new(),
        approximate: false,
        history_version: None,
    };
    let done = run.node(&target.node, request.time)?;
    let value = run.pick(&target, &done)?;
    Ok(Evaluated {
        target,
        value,
        key: done.key,
        time_varying: done.varies,
        timings: run.timings,
        approximate: run.approximate,
    })
}

impl Run<'_> {
    fn pick(&self, port: &PortRef, done: &Done) -> Result<Value, EvalError> {
        let instance = &self.comp.nodes[&port.node];
        let def = self
            .env
            .registry
            .get(&instance.kind, instance.version)
            .expect("evaluated nodes are registered");
        let i = def
            .meta()
            .outputs
            .iter()
            .position(|p| p.id == port.port)
            .ok_or_else(|| EvalError::NoPort {
                node: port.node.clone(),
                port: port.port.clone(),
            })?;
        Ok(done.outputs[i].clone())
    }

    fn node(&mut self, id: &str, time: Rational) -> Result<Done, EvalError> {
        let at = (id.to_owned(), time);
        if let Some(done) = self.memo.get(&at) {
            return Ok(done.clone());
        }
        if !self.active.insert(at.clone()) {
            return Err(EvalError::Cycle { node: id.into() });
        }
        let result = self.compute(id, time);
        self.active.remove(&at);
        let done = result?;
        self.memo.insert(at, done.clone());
        Ok(done)
    }

    fn compute(&mut self, id: &str, time: Rational) -> Result<Done, EvalError> {
        let env = self.env;
        let instance = self
            .comp
            .nodes
            .get(id)
            .ok_or_else(|| EvalError::NoNode { node: id.into() })?;
        let def = env
            .registry
            .get(&instance.kind, instance.version)
            .ok_or_else(|| EvalError::UnknownKind {
                node: id.into(),
                kind: instance.kind.clone(),
                version: instance.version,
            })?
            .clone();
        let meta = def.meta();

        let mut varies = meta.caps.time_varying || meta.caps.temporal != Temporal::Stateless;
        let mut keys = KeyBuilder::new("node");
        keys.str(&meta.kind).u64(u64::from(meta.version));

        let mut inputs = Vec::with_capacity(meta.inputs.len());
        let mut input_keys = Vec::with_capacity(meta.inputs.len());
        for port in &meta.inputs {
            let edge = self.comp.edge_into(&PortRef::new(id, &port.id));
            match edge {
                Some(edge) => {
                    let done = self.node(&edge.from.node, time)?;
                    let value = self.pick(&edge.from, &done)?;
                    if value.port_type() != port.ty {
                        return Err(EvalError::Node {
                            node: id.into(),
                            message: format!("input {:?} got {:?}, not {:?}", port.id, value.port_type(), port.ty),
                        });
                    }
                    varies |= done.varies;
                    keys.key(done.key).str(&edge.from.port);
                    let mut port_key = KeyBuilder::new("port");
                    input_keys.push(Some(port_key.key(done.key).str(&edge.from.port).finish()));
                    inputs.push(Some(value));
                }
                None if port.optional || instance.bypass => {
                    keys.str("-");
                    input_keys.push(None);
                    inputs.push(None);
                }
                None => {
                    return Err(EvalError::MissingInput {
                        node: id.into(),
                        port: port.id.clone(),
                    });
                }
            }
        }

        if instance.bypass {
            // A bypassed node passes on its first input of the type of its first output.
            let first = meta.outputs.first().map(|p| p.ty);
            let through = inputs.iter().flatten().find(|v| Some(v.port_type()) == first).cloned();
            let Some(value) = through else {
                return Err(EvalError::Node {
                    node: id.into(),
                    message: "bypassed, but no input can stand in for the output".into(),
                });
            };
            if meta.outputs.len() != 1 {
                return Err(EvalError::Node {
                    node: id.into(),
                    message: "only nodes with one output can be bypassed".into(),
                });
            }
            keys.str("bypass");
            return Ok(Done {
                outputs: Arc::from(vec![value]),
                key: keys.finish(),
                varies,
            });
        }

        let (params, params_vary, asset_hashes) = self.params(id, time)?;
        varies |= params_vary || def.varies_with_time(&params);
        let canonical = output_params(&meta.params, &params);
        keys.str(&canonical);
        for h in &asset_hashes {
            keys.bytes(&h.to_le_bytes());
        }
        keys.u64(self.quality as u64)
            .u64(u64::from(self.comp.width))
            .u64(u64::from(self.comp.height))
            .u64(self.comp.fps.num() as u64)
            .u64(self.comp.fps.den() as u64)
            .u64(u64::from(self.project.settings.color_management));
        if varies {
            keys.u64(time.num() as u64).u64(time.den() as u64);
        }
        let seed = hash::derive(self.project.settings.seed, xxhash_rust::xxh3::xxh3_64(id.as_bytes()));
        if meta.caps.determinism == Determinism::Seeded {
            keys.u64(seed);
        }
        let edits = self.edits(id, &mut keys)?;
        let mut history = match meta.caps.temporal {
            Temporal::Stateful { preroll } => Some(self.restore_state(id, time, preroll)?),
            _ => None,
        };
        if let Some(history) = &mut history {
            history.advance(time, &input_keys, &canonical, &asset_hashes);
            keys.key(history.key);
            self.approximate |= history.approximate;
        }
        let key = keys.finish();

        // Cached pixels cannot restore an opaque node state. Stateful nodes must run to advance
        // it; their history keys still let downstream nodes and derived inputs reuse results.
        if history.is_none()
            && let Some(outputs) = env.cache.get(key)
        {
            self.timings.push(NodeTiming {
                node: id.into(),
                kind: meta.kind.clone(),
                ms: 0.0,
                cached: true,
            });
            return Ok(Done { outputs, key, varies });
        }

        if env.cancel.is_cancelled() {
            return Err(EvalError::Cancelled);
        }

        let mut slot = history.as_mut().and_then(|history| history.state.take());
        let start = env.clock.now_ms();
        let outputs = self.run(id, time, &def, (&inputs, &input_keys), &params, seed, &mut slot)?;
        let ms = env.clock.now_ms() - start;
        if let (Some(mut history), Some(states)) = (history, env.states) {
            history.state = slot;
            history.approximate |= self.approximate;
            states.put(self.comp_id, id, time, history);
        }
        let outputs: Outputs = match edits {
            Some(edits) => Arc::from(apply_edits(outputs, &edits)),
            None => Arc::from(outputs),
        };
        env.cache.put(key, outputs.clone(), ms);
        self.timings.push(NodeTiming {
            node: id.into(),
            kind: meta.kind.clone(),
            ms,
            cached: false,
        });
        Ok(Done { outputs, key, varies })
    }

    /// Runs the node itself, isolated from panics.
    #[expect(clippy::too_many_arguments, reason = "the pieces of one node run")]
    fn run(
        &self,
        id: &str,
        time: Rational,
        def: &Arc<dyn crate::NodeDef>,
        (inputs, input_keys): (&[Option<Value>], &[Option<Key>]),
        params: &Params,
        seed: u64,
        state: &mut Option<State>,
    ) -> Result<Vec<Value>, EvalError> {
        let env = self.env;
        let meta = def.meta();
        let send = |value: &Value| {
            if let Some(partial) = env.partial {
                partial(id, value);
            }
        };
        let mut cx = EvalCx {
            node: id,
            time,
            fps: self.comp.fps,
            frame: time.frame(self.comp.fps),
            quality: self.quality,
            seed,
            comp_size: (self.comp.width, self.comp.height),
            cancel: env.cancel,
            assets: env.assets,
            state: StateSlot::Borrowed(state),
            partial: Some(&send),
            cache: Some(env.cache),
            input_keys,
        };
        let result = catch_unwind(AssertUnwindSafe(|| def.eval(&mut cx, inputs, params)));
        let outputs = match result {
            Ok(Ok(outputs)) => outputs,
            Ok(Err(NodeError::Cancelled)) => return Err(EvalError::Cancelled),
            Ok(Err(NodeError::MissingInput(port))) => {
                return Err(EvalError::MissingInput { node: id.into(), port });
            }
            Ok(Err(e)) => {
                return Err(EvalError::Node {
                    node: id.into(),
                    message: e.to_string(),
                });
            }
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".into());
                return Err(EvalError::Panic {
                    node: id.into(),
                    message,
                });
            }
        };
        let types_match = outputs.len() == meta.outputs.len()
            && outputs.iter().zip(&meta.outputs).all(|(v, p)| v.port_type() == p.ty);
        if !types_match {
            return Err(EvalError::Node {
                node: id.into(),
                message: "returned outputs that do not match its ports".into(),
            });
        }
        Ok(outputs)
    }

    /// The state a stateful node continues from at `time`: its own from the frame before, or
    /// after a seek, the state left by replaying up to `preroll` earlier frames.
    fn restore_state(&mut self, id: &str, time: Rational, preroll: u32) -> Result<History, EvalError> {
        let period = self.comp.fps.period();
        let version = self.history_version();
        if let Some((at, history)) = self.env.states.and_then(|states| states.take(self.comp_id, id))
            && at + period == time
            && history.version == version
        {
            return Ok(history);
        }
        let first = (time - Rational::of_frame(i64::from(preroll), self.comp.fps)).max(Rational::ZERO);
        let mut key = KeyBuilder::new("history-start");
        key.key(version).str(id).u64(first.num() as u64).u64(first.den() as u64);
        let mut history = History {
            version,
            key: key.finish(),
            approximate: first > Rational::ZERO,
            state: None,
        };
        let mut t = first;
        while t < time {
            self.env.cancel.check().map_err(|_| EvalError::Cancelled)?;
            // Replay through `run`, not `node`: replayed frames must not come from the cache.
            let instance = &self.comp.nodes[id];
            let def = self
                .env
                .registry
                .get(&instance.kind, instance.version)
                .expect("checked")
                .clone();
            let mut inputs = Vec::new();
            let mut input_keys = Vec::new();
            for port in &def.meta().inputs {
                inputs.push(match self.comp.edge_into(&PortRef::new(id, &port.id)) {
                    Some(edge) => {
                        let done = self.node(&edge.from.node, t)?;
                        let mut key = KeyBuilder::new("port");
                        input_keys.push(Some(key.key(done.key).str(&edge.from.port).finish()));
                        Some(self.pick(&edge.from, &done)?)
                    }
                    None => {
                        input_keys.push(None);
                        None
                    }
                });
            }
            let (params, _, hashes) = self.params(id, t)?;
            history.advance(t, &input_keys, &output_params(&def.meta().params, &params), &hashes);
            let seed = hash::derive(self.project.settings.seed, xxhash_rust::xxh3::xxh3_64(id.as_bytes()));
            self.run(id, t, &def, (&inputs, &input_keys), &params, seed, &mut history.state)?;
            t = t + period;
        }
        Ok(history)
    }

    /// A conservative version for continuing state: all computational data in this composition,
    /// including unsampled keyframes and expressions, plus asset contents. UI moves and labels
    /// do not reset playback. Computed once, only if a stateful node needs it.
    fn history_version(&mut self) -> Key {
        if let Some(version) = self.history_version {
            return version;
        }
        let nodes: Vec<_> = self
            .comp
            .nodes
            .iter()
            .map(|(id, n)| (id, &n.kind, n.version, n.bypass, &n.params))
            .collect();
        let document = json!([
            self.comp.width,
            self.comp.height,
            self.comp.fps,
            self.quality,
            self.project.settings,
            self.project.assets,
            nodes,
            self.comp.edges,
            self.comp.overrides
        ]);
        let mut key = KeyBuilder::new("history-version");
        key.str(&document.to_string());
        hash_assets(&document, self.env.assets, &mut key);
        for id in self.project.assets.keys() {
            if let Some(hash) = self.env.assets.hash(id) {
                key.str(id).bytes(&hash.to_le_bytes());
            }
        }
        let version = key.finish();
        self.history_version = Some(version);
        version
    }

    /// The node's parameters at `time`, checked; whether any of them change over time; and the
    /// content hashes of assets they name.
    fn params(&mut self, id: &str, time: Rational) -> Result<(Params, bool, Vec<u128>), EvalError> {
        let instance = &self.comp.nodes[id];
        let def = self
            .env
            .registry
            .get(&instance.kind, instance.version)
            .expect("checked")
            .clone();
        let mut values = std::collections::BTreeMap::new();
        let mut varies = false;
        let mut hashes = Vec::new();
        for spec in &def.meta().params {
            let error = |message: String| EvalError::Param {
                node: id.into(),
                param: spec.id.clone(),
                message,
            };
            let raw = match instance.params.get(&spec.id) {
                None => spec.default.clone(),
                Some(ParamValue::Const(v)) => v.clone(),
                Some(ParamValue::Keyed(keys)) => {
                    varies |= keys.windows(2).any(|w| w[0].value != w[1].value);
                    ParamValue::sample(keys, time).unwrap_or_else(|| spec.default.clone())
                }
                Some(ParamValue::Expr(source)) => {
                    varies = true;
                    let expressions = self
                        .env
                        .expressions
                        .ok_or_else(|| error("this engine has no expression support".into()))?;
                    let comp = self.comp;
                    let lookup = |path: &str| -> Option<Json> {
                        let (node, param) = path.split_once('.')?;
                        match comp.nodes.get(node)?.params.get(param)? {
                            ParamValue::Const(v) => Some(v.clone()),
                            ParamValue::Keyed(keys) => ParamValue::sample(keys, time),
                            _ => None,
                        }
                    };
                    let vars = ExprVars {
                        t: time.to_f64(),
                        frame: time.frame(self.comp.fps),
                        fps: self.comp.fps.to_f64(),
                        param: &lookup,
                    };
                    expressions.eval(source, &vars).map_err(error)?
                }
                Some(ParamValue::Link(from)) => {
                    let done = self.node(&from.node, time)?;
                    varies |= done.varies;
                    match self.pick(from, &done)? {
                        Value::Signal(s) => s.to_json(),
                        other => return Err(error(format!("linked to a {:?} port", other.port_type()))),
                    }
                }
            };
            let mut value = spec.check(&raw).map_err(error)?;
            match (&spec.kind, &value) {
                (ParamKind::Palette, Json::Object(o)) => {
                    let asset = o.get("asset").and_then(Json::as_str).unwrap_or_default();
                    let bytes = self.env.assets.bytes(asset).map_err(error)?;
                    let ext = self
                        .project
                        .assets
                        .get(asset)
                        .and_then(|a| a.name.rsplit_once('.'))
                        .map(|(_, e)| e);
                    let palette = Palette::read(&bytes, ext).map_err(|e| error(e.to_string()))?;
                    value = json!(palette.colors().iter().map(ToString::to_string).collect::<Vec<_>>());
                }
                (ParamKind::Asset { .. }, Json::String(asset)) => {
                    hashes.push(self.env.assets.hash(asset).unwrap_or(0));
                }
                _ => {}
            }
            values.insert(spec.id.clone(), value);
        }
        Ok((Params::new(values), varies, hashes))
    }

    /// The hand edits on this node's output, adding their hashes to the key.
    fn edits(&self, id: &str, keys: &mut KeyBuilder) -> Result<Option<Edits>, EvalError> {
        let mut all = Edits::None;
        for o in self.comp.overrides.values().filter(|o| o.node == id) {
            let bytes = self.env.assets.bytes(&o.blob).map_err(|message| EvalError::Node {
                node: id.into(),
                message: format!("edits: {message}"),
            })?;
            keys.bytes(&bytes);
            let edits = Edits::decode(&bytes).map_err(|message| EvalError::Node {
                node: id.into(),
                message,
            })?;
            all = match (all, edits) {
                (Edits::None, e) => e,
                (Edits::Pixels(mut a), Edits::Pixels(b)) => {
                    a.extend(b);
                    Edits::Pixels(a)
                }
                (Edits::Cells(mut a), Edits::Cells(b)) => {
                    a.extend(b);
                    Edits::Cells(a)
                }
                (a, _) => a,
            };
        }
        Ok((all != Edits::None).then_some(all))
    }
}

fn output_params(specs: &[ParamSpec], params: &Params) -> String {
    let values: serde_json::Map<String, Json> = specs
        .iter()
        .filter(|p| p.affects_output)
        .map(|p| (p.id.clone(), params.get(&p.id).clone()))
        .collect();
    Json::Object(values).to_string()
}

/// Asset ids can occur in constants, palette references, keyframes and override blobs, even
/// before their metadata is added to Project::assets.
fn hash_assets(value: &Json, assets: &dyn Assets, key: &mut KeyBuilder) {
    match value {
        Json::String(id) => {
            if let Some(hash) = assets.hash(id) {
                key.str(id).bytes(&hash.to_le_bytes());
            }
        }
        Json::Array(values) => {
            for value in values {
                hash_assets(value, assets, key);
            }
        }
        Json::Object(values) => {
            for value in values.values() {
                hash_assets(value, assets, key);
            }
        }
        _ => {}
    }
}

fn apply_edits(mut outputs: Vec<Value>, edits: &Edits) -> Vec<Value> {
    if let Some(first) = outputs.first_mut() {
        let edited = match &*first {
            Value::Indexed { image, scale } => Value::Indexed {
                image: Arc::new(edits.apply_indexed(image)),
                scale: *scale,
            },
            Value::Bitmap { bits, colors, scale } => Value::Bitmap {
                bits: Arc::new(edits.apply_bitmap(bits)),
                colors: *colors,
                scale: *scale,
            },
            Value::CharGrid(grid) => Value::CharGrid(Arc::new(edits.apply_grid(grid))),
            other => other.clone(),
        };
        *first = edited;
    }
    outputs
}
