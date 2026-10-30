use std::any::Any;
use std::sync::Arc;

use dither_base::{CancelToken, Cancelled, Image, Rect};
use serde::{Deserialize, Serialize};

use crate::param::{ParamSpec, Params};
use crate::value::{PortType, Value};
use crate::{Rational, Signal};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortSpec {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ty: PortType,
    /// Whether the node runs without this input connected.
    #[serde(default)]
    pub optional: bool,
}

impl PortSpec {
    pub fn new(id: &str, label: &str, ty: PortType) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            ty,
            optional: false,
        }
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

/// How far a node looks around each output pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Spatial {
    Pointwise,
    Neighborhood {
        radius: u32,
    },
    /// Every output pixel may depend on every input pixel (error diffusion, histograms).
    Global,
}

/// How a node depends on time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Temporal {
    Stateless,
    /// Carries state from the previous frame; seeking replays `preroll` frames first.
    Stateful {
        preroll: u32,
    },
    /// Reads inputs at neighbouring frames.
    Window {
        past: u32,
        future: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Determinism {
    /// The same inputs and parameters give the same bits.
    Exact,
    /// Exact for the same seed; the seed is in the cache key.
    Seeded,
    /// May differ between CPU and GPU within tolerance.
    BackendDependent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub spatial: Spatial,
    /// Runs row by row with memory proportional to the width.
    pub streamable: bool,
    pub temporal: Temporal,
    pub determinism: Determinism,
    /// Sends improving partial results (stippling, DBS).
    pub progressive: bool,
    /// Only changes how a result looks; can run in the display worker.
    pub display_stage: bool,
    /// The output changes with time even when the inputs and parameters do not (video, LFOs).
    pub time_varying: bool,
}

impl Capabilities {
    pub const POINTWISE: Self = Self {
        spatial: Spatial::Pointwise,
        streamable: true,
        temporal: Temporal::Stateless,
        determinism: Determinism::Exact,
        progressive: false,
        display_stage: false,
        time_varying: false,
    };

    pub const GLOBAL: Self = Self {
        spatial: Spatial::Global,
        streamable: false,
        ..Self::POINTWISE
    };

    pub const fn neighborhood(radius: u32) -> Self {
        Self {
            spatial: Spatial::Neighborhood { radius },
            ..Self::POINTWISE
        }
    }

    pub const fn seeded(mut self) -> Self {
        self.determinism = Determinism::Seeded;
        self
    }

    pub const fn progressive(mut self) -> Self {
        self.progressive = true;
        self
    }

    pub const fn display_stage(mut self) -> Self {
        self.display_stage = true;
        self
    }

    pub const fn time_varying(mut self) -> Self {
        self.time_varying = true;
        self
    }

    pub const fn stateful(mut self, preroll: u32) -> Self {
        self.temporal = Temporal::Stateful { preroll };
        self
    }
}

/// Everything about a node type that does not change while it runs: what the registry lists, the
/// UI builds panels from and evaluation checks against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeMeta {
    /// `family.name`, such as `halftone.diffusion`.
    pub kind: String,
    /// Raised whenever the output changes for the same inputs and parameters; old versions stay.
    pub version: u32,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
    pub params: Vec<ParamSpec>,
    pub caps: Capabilities,
}

impl NodeMeta {
    pub fn new(kind: &str, version: u32, label: &str) -> Self {
        Self {
            kind: kind.into(),
            version,
            label: label.into(),
            description: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            params: Vec::new(),
            caps: Capabilities::POINTWISE,
        }
    }

    pub fn describe(mut self, text: &str) -> Self {
        self.description = text.into();
        self
    }

    pub fn input(mut self, id: &str, label: &str, ty: PortType) -> Self {
        self.inputs.push(PortSpec::new(id, label, ty));
        self
    }

    pub fn optional_input(mut self, id: &str, label: &str, ty: PortType) -> Self {
        self.inputs.push(PortSpec::new(id, label, ty).optional());
        self
    }

    pub fn output(mut self, id: &str, label: &str, ty: PortType) -> Self {
        self.outputs.push(PortSpec::new(id, label, ty));
        self
    }

    pub fn param(mut self, spec: ParamSpec) -> Self {
        self.params.push(spec);
        self
    }

    pub fn params(mut self, specs: impl IntoIterator<Item = ParamSpec>) -> Self {
        self.params.extend(specs);
        self
    }

    pub fn caps(mut self, caps: Capabilities) -> Self {
        self.caps = caps;
        self
    }

    pub fn family(&self) -> &str {
        self.kind.split('.').next().unwrap_or("")
    }

    pub fn param_spec(&self, id: &str) -> Option<&ParamSpec> {
        self.params.iter().find(|p| p.id == id)
    }

    /// Defaults for every parameter, overridden by `values`.
    pub fn defaults(&self, values: &[(&str, serde_json::Value)]) -> Params {
        Params::with_defaults(&self.params, values)
    }
}

/// How much effort an evaluation may spend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// A first look while dragging: slow nodes may take shortcuts.
    Draft,
    #[default]
    Preview,
    /// Exports: progressive nodes run to the end.
    Final,
}

/// The input region a node needs for an output region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoiNeed {
    Same,
    Grow(u32),
    Whole,
    Region(Rect),
}

/// What a node expects to use, so the planner can refuse what would not fit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Estimate {
    pub bytes: u64,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum NodeError {
    #[error("cancelled")]
    Cancelled,
    #[error("input {0:?} is not connected")]
    MissingInput(String),
    #[error("{0}")]
    Failed(String),
}

impl NodeError {
    pub fn failed(message: impl std::fmt::Display) -> Self {
        Self::Failed(message.to_string())
    }
}

impl From<Cancelled> for NodeError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

/// Information about a video or audio asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    pub duration: Rational,
    pub has_audio: bool,
}

/// Asset contents for evaluation. The engine implements it over its decoded-asset store; tests
/// use [`NoAssets`] or a map.
pub trait Assets: Send + Sync {
    /// A decoded still image.
    fn image(&self, id: &str) -> Result<Arc<Image>, String>;
    /// The raw bytes of any asset.
    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String>;
    /// A content hash, which goes into the cache keys of nodes that read the asset.
    fn hash(&self, id: &str) -> Option<u128>;
    /// The video frame showing at `time`.
    fn video_frame(&self, id: &str, _time: Rational) -> Result<Arc<Image>, String> {
        Err(format!("asset {id:?} is not a video this engine can decode"))
    }
    fn media_info(&self, _id: &str) -> Option<MediaInfo> {
        None
    }
    /// Audio features of an audio or video asset at `time`.
    fn audio_features(&self, id: &str, _time: Rational) -> Result<crate::AudioFeatures, String> {
        Err(format!("asset {id:?} has no audio this engine can read"))
    }
}

/// No assets at all.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAssets;

impl Assets for NoAssets {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        Err(format!("no asset {id:?}"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        Err(format!("no asset {id:?}"))
    }

    fn hash(&self, _id: &str) -> Option<u128> {
        None
    }
}

/// Values an expression can read.
pub struct ExprVars<'a> {
    pub t: f64,
    pub frame: i64,
    pub fps: f64,
    /// `param("node.param")`: another parameter's value at the same time.
    pub param: &'a dyn Fn(&str) -> Option<serde_json::Value>,
}

/// Parameter expressions. The engine plugs in Rhai (`dither-plugin`); without it expressions fail.
pub trait Expressions: Send + Sync {
    fn eval(&self, source: &str, vars: &ExprVars<'_>) -> Result<serde_json::Value, String>;
}

/// The state a stateful node keeps between frames.
pub type State = Box<dyn Any + Send>;

/// Where [`EvalCx::state`] lives: the evaluator's store for nodes in a graph, the context itself
/// for nodes run alone.
pub(crate) enum StateSlot<'a> {
    Borrowed(&'a mut Option<State>),
    Owned(Option<State>),
}

impl StateSlot<'_> {
    fn get(&mut self) -> &mut Option<State> {
        match self {
            Self::Borrowed(slot) => slot,
            Self::Owned(slot) => slot,
        }
    }
}

/// What a node sees while it runs, besides its inputs and parameters.
pub struct EvalCx<'a> {
    pub node: &'a str,
    pub time: Rational,
    pub fps: Rational,
    /// The frame at `time`.
    pub frame: i64,
    pub quality: Quality,
    /// Derived from the project seed and the node id; nodes mix in their own seed parameter.
    pub seed: u64,
    /// The composition size in composition pixels.
    pub comp_size: (u32, u32),
    pub cancel: &'a CancelToken,
    pub assets: &'a dyn Assets,
    pub(crate) state: StateSlot<'a>,
    pub(crate) partial: Option<&'a (dyn Fn(&Value) + Sync)>,
    pub(crate) cache: Option<&'a crate::Cache>,
    pub(crate) input_keys: &'a [Option<crate::Key>],
}

impl<'a> EvalCx<'a> {
    /// A context for running a node outside a graph, as tests and the CLI do.
    pub fn standalone(cancel: &'a CancelToken, assets: &'a dyn Assets) -> Self {
        Self {
            node: "",
            time: Rational::ZERO,
            fps: Rational::from_int(30),
            frame: 0,
            quality: Quality::Final,
            seed: 0,
            comp_size: (0, 0),
            cancel,
            assets,
            state: StateSlot::Owned(None),
            partial: None,
            cache: None,
            input_keys: &[],
        }
    }

    pub fn check(&self) -> Result<(), NodeError> {
        self.cancel.check().map_err(NodeError::from)
    }

    /// The node's state from the previous frame, created with `Default` the first time. Only
    /// stateful nodes keep it between frames.
    pub fn state<T: Any + Send + Default>(&mut self) -> &mut T {
        let slot = self.state.get();
        if !matches!(slot, Some(s) if s.is::<T>()) {
            *slot = Some(Box::new(T::default()));
        }
        slot.as_mut()
            .and_then(|s| s.downcast_mut())
            .expect("state of the type just stored")
    }

    /// A value made from input `input` alone and `args` (such as the input at a working resolution),
    /// computed once and shared through the cache with every node that derives the same thing.
    pub fn derive(
        &self,
        input: usize,
        tag: &str,
        args: &[u64],
        make: impl FnOnce() -> Result<Value, NodeError>,
    ) -> Result<Value, NodeError> {
        let (Some(cache), Some(Some(source))) = (self.cache, self.input_keys.get(input)) else {
            return make();
        };
        let mut keys = crate::cache::KeyBuilder::new("derived");
        keys.key(*source).str(tag);
        for a in args {
            keys.u64(*a);
        }
        let key = keys.finish();
        if let Some(hit) = cache.get(key) {
            return Ok(hit[0].clone());
        }
        let value = make()?;
        cache.put(key, Arc::from(vec![value.clone()]), 1.0);
        Ok(value)
    }

    /// Sends an intermediate result of a progressive node.
    pub fn partial(&self, value: &Value) {
        if let Some(send) = self.partial {
            send(value);
        }
    }

    /// The seed for a node's own seed parameter, mixed with the context seed and, when
    /// `per_frame`, the frame.
    pub fn seed_for(&self, own: u64, per_frame: bool) -> u64 {
        let base = dither_base::hash::derive(self.seed, own);
        if per_frame {
            dither_base::hash::derive(base, self.frame as u64)
        } else {
            base
        }
    }
}

/// A node type. Built-in nodes and plugins implement the same trait.
pub trait NodeDef: Send + Sync + 'static {
    fn meta(&self) -> &NodeMeta;

    /// Computes the outputs, one per output port in order. `inputs` follow the input ports; an
    /// unconnected optional input is `None`.
    fn eval(&self, cx: &mut EvalCx<'_>, inputs: &[Option<Value>], params: &Params) -> Result<Vec<Value>, NodeError>;

    /// The input region needed for an output region.
    fn input_roi(&self, _out: Rect, _params: &Params) -> RoiNeed {
        match self.meta().caps.spatial {
            Spatial::Pointwise => RoiNeed::Same,
            Spatial::Neighborhood { radius } => RoiNeed::Grow(radius),
            Spatial::Global => RoiNeed::Whole,
        }
    }

    fn estimate(&self, _params: &Params, _inputs: &[Option<(u32, u32)>]) -> Estimate {
        Estimate::default()
    }

    /// Whether these parameters make the output change with time (a seed that includes the frame).
    fn varies_with_time(&self, _params: &Params) -> bool {
        false
    }

    /// Updates parameters saved by an older version of this node.
    fn migrate(&self, _from: u32, _params: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        Ok(())
    }
}

/// Reads input `i` as a given type, or explains what is wrong.
pub fn input<'v, T>(
    inputs: &'v [Option<Value>],
    i: usize,
    name: &str,
    pick: impl Fn(&'v Value) -> Option<T>,
) -> Result<T, NodeError> {
    let value = inputs
        .get(i)
        .and_then(Option::as_ref)
        .ok_or_else(|| NodeError::MissingInput(name.into()))?;
    pick(value).ok_or_else(|| NodeError::failed(format!("input {name:?} has the wrong type")))
}

/// An optional input of a given type.
pub fn optional<'v, T>(inputs: &'v [Option<Value>], i: usize, pick: impl Fn(&'v Value) -> Option<T>) -> Option<T> {
    inputs.get(i).and_then(Option::as_ref).and_then(pick)
}

/// A scalar signal input, or `default` when unconnected.
pub fn scalar(inputs: &[Option<Value>], i: usize, default: f64) -> f64 {
    optional(inputs, i, |v| match v.as_signal()? {
        Signal::Scalar(s) => Some(*s),
        _ => None,
    })
    .unwrap_or(default)
}

/// The signature of a node's evaluation.
pub trait EvalFn:
    Fn(&mut EvalCx<'_>, &[Option<Value>], &Params) -> Result<Vec<Value>, NodeError> + Send + Sync + 'static
{
}

impl<F> EvalFn for F where
    F: Fn(&mut EvalCx<'_>, &[Option<Value>], &Params) -> Result<Vec<Value>, NodeError> + Send + Sync + 'static
{
}

/// A node made of its meta and a function, which is how most built-in nodes are written.
pub struct FnNode<F> {
    meta: NodeMeta,
    eval: F,
    varies: Option<fn(&Params) -> bool>,
}

impl<F: EvalFn> FnNode<F> {
    pub fn new(meta: NodeMeta, eval: F) -> Self {
        Self {
            meta,
            eval,
            varies: None,
        }
    }

    /// Marks the output as changing with time for some parameters (a seed that includes the frame).
    pub fn varies(mut self, when: fn(&Params) -> bool) -> Self {
        self.varies = Some(when);
        self
    }
}

impl<F: EvalFn> NodeDef for FnNode<F> {
    fn meta(&self) -> &NodeMeta {
        &self.meta
    }

    fn eval(&self, cx: &mut EvalCx<'_>, inputs: &[Option<Value>], params: &Params) -> Result<Vec<Value>, NodeError> {
        (self.eval)(cx, inputs, params)
    }

    fn varies_with_time(&self, params: &Params) -> bool {
        self.varies.is_some_and(|f| f(params))
    }
}
