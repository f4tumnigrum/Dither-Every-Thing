//! The document: what a project file holds and what the UI keeps authoritative. The engine holds a
//! mirror, changed only by [`DocOp`]s.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::param::ParamValue;
use crate::{Rational, Registry};

/// The project file format version. Each step up has a migration in [`migrate`].
pub const SCHEMA_VERSION: u32 = 1;

pub type NodeId = String;
pub type CompId = String;
pub type AssetId = String;

/// An output or input of a node.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PortRef {
    pub node: NodeId,
    pub port: String,
}

impl PortRef {
    pub fn new(node: &str, port: &str) -> Self {
        Self {
            node: node.into(),
            port: port.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeInstance {
    pub kind: String,
    /// The node version the project was made with, which decides how it renders.
    pub version: u32,
    #[serde(default)]
    pub params: BTreeMap<String, ParamValue>,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// UI-only data (position in the node editor): never read by the engine, never in a cache key.
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub ui: Json,
}

impl NodeInstance {
    pub fn new(kind: &str, version: u32) -> Self {
        Self {
            kind: kind.into(),
            version,
            params: BTreeMap::new(),
            bypass: false,
            label: None,
            ui: Json::Null,
        }
    }

    pub fn with(mut self, param: &str, value: Json) -> Self {
        self.params.insert(param.into(), ParamValue::Const(value));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Edge {
    pub from: PortRef,
    pub to: PortRef,
}

/// A clip on a timeline track: part of a media asset placed in composition time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub asset: AssetId,
    /// Where the clip starts in the composition.
    pub start: Rational,
    /// The span of the source it plays.
    pub source_in: Rational,
    pub source_out: Rational,
    /// Playback speed; 1 is normal.
    #[serde(default = "one")]
    pub speed: Rational,
    #[serde(default)]
    pub looped: bool,
}

fn one() -> Rational {
    Rational::ONE
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Timeline {
    pub tracks: Vec<Track>,
    /// Named times.
    pub markers: BTreeMap<String, Rational>,
}

/// A hand edit kept on top of a node's output: palette indices for pixels or characters for cells,
/// stored as a blob asset so large edits stay out of the document JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Override {
    pub node: NodeId,
    pub blob: AssetId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Composition {
    pub name: String,
    /// Size in composition pixels.
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    pub duration: Rational,
    /// `"#rrggbb"`.
    #[serde(default = "black")]
    pub background: String,
    #[serde(default)]
    pub nodes: BTreeMap<NodeId, NodeInstance>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    /// What views and exports show by default, first first.
    #[serde(default)]
    pub outputs: Vec<PortRef>,
    #[serde(default)]
    pub timeline: Timeline,
    #[serde(default)]
    pub overrides: BTreeMap<String, Override>,
    /// UI-only: the layer-stack view of the graph.
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub layers: Json,
}

fn black() -> String {
    "#000000".into()
}

impl Composition {
    pub fn new(name: &str, width: u32, height: u32) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            fps: Rational::from_int(30),
            duration: Rational::from_int(10),
            background: black(),
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            outputs: Vec::new(),
            timeline: Timeline::default(),
            overrides: BTreeMap::new(),
            layers: Json::Null,
        }
    }

    /// The edge into input `to`, if connected.
    pub fn edge_into(&self, to: &PortRef) -> Option<&Edge> {
        self.edges.iter().find(|e| &e.to == to)
    }

    /// Whether `from` is reachable from `to` by following edges downstream.
    fn reaches(&self, from: &str, to: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(node) = stack.pop() {
            if node == to {
                return true;
            }
            if seen.insert(node) {
                stack.extend(
                    self.edges
                        .iter()
                        .filter(|e| e.from.node == node)
                        .map(|e| e.to.node.as_str()),
                );
            }
        }
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    Font,
    Palette,
    Lut,
    ThresholdMap,
    Glyphs,
    Patterns,
    Model,
    Blob,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssetSource {
    /// Stored in the project file under its hash.
    Embedded,
    /// A file next to the project, found again by hash when moved.
    Linked { path: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub kind: AssetKind,
    pub name: String,
    /// BLAKE3 of the contents, hex.
    pub hash: String,
    pub source: AssetSource,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub meta: Json,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Mixed with node ids into each node's seed.
    pub seed: u64,
    /// Forces CPU implementations before quantization, for bit-exact results across machines.
    #[serde(default)]
    pub canonical: bool,
    /// Applies embedded ICC profiles on import.
    #[serde(default = "yes")]
    pub color_management: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            seed: 0,
            canonical: false,
            color_management: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    /// The app version that created the project.
    #[serde(default)]
    pub app_version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    #[serde(default)]
    pub meta: Meta,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub assets: BTreeMap<AssetId, Asset>,
    #[serde(default)]
    pub compositions: BTreeMap<CompId, Composition>,
    /// Presets and node groups saved with the project.
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub library: Json,
    #[serde(default)]
    pub export_profiles: BTreeMap<String, Json>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            meta: Meta::default(),
            settings: Settings::default(),
            assets: BTreeMap::new(),
            compositions: BTreeMap::new(),
            library: Json::Null,
            export_profiles: BTreeMap::new(),
        }
    }
}

/// A typed change to the document. Each batch carries a revision; the engine never changes the
/// document on its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DocOp {
    SetParam {
        comp: CompId,
        node: NodeId,
        param: String,
        value: ParamValue,
    },
    /// Back to the default.
    ResetParam {
        comp: CompId,
        node: NodeId,
        param: String,
    },
    SetBypass {
        comp: CompId,
        node: NodeId,
        bypass: bool,
    },
    SetLabel {
        comp: CompId,
        node: NodeId,
        label: Option<String>,
    },
    SetNodeUi {
        comp: CompId,
        node: NodeId,
        ui: Json,
    },
    AddNode {
        comp: CompId,
        id: NodeId,
        node: NodeInstance,
    },
    /// Removes the node and its edges.
    RemoveNode {
        comp: CompId,
        node: NodeId,
    },
    /// Replaces whatever fed `to` before.
    Connect {
        comp: CompId,
        from: PortRef,
        to: PortRef,
    },
    Disconnect {
        comp: CompId,
        to: PortRef,
    },
    SetOutputs {
        comp: CompId,
        outputs: Vec<PortRef>,
    },
    UpsertComposition {
        comp: CompId,
        composition: Composition,
    },
    RemoveComposition {
        comp: CompId,
    },
    /// Size, rate, duration and background, leaving the graph alone.
    SetCompositionProps {
        comp: CompId,
        width: u32,
        height: u32,
        fps: Rational,
        duration: Rational,
        background: String,
    },
    SetTimeline {
        comp: CompId,
        timeline: Timeline,
    },
    SetOverride {
        comp: CompId,
        id: String,
        value: Option<Override>,
    },
    UpsertAsset {
        id: AssetId,
        asset: Asset,
    },
    RemoveAsset {
        id: AssetId,
    },
    SetSettings {
        settings: Settings,
    },
    SetMeta {
        meta: Meta,
    },
    SetLibrary {
        library: Json,
    },
    SetExportProfile {
        name: String,
        profile: Option<Json>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocError {
    #[error("no composition {0:?}")]
    NoComposition(String),
    #[error("no node {0:?}")]
    NoNode(String),
    #[error("node {0:?} already exists")]
    NodeExists(String),
    #[error("no node type {kind:?} version {version}")]
    UnknownKind { kind: String, version: u32 },
    #[error("node {node:?} has no {side} port {port:?}")]
    NoPort {
        node: String,
        port: String,
        side: &'static str,
    },
    #[error("cannot connect {from} to {to}")]
    TypeMismatch { from: String, to: String },
    #[error("the connection would make a cycle")]
    Cycle,
    #[error("parameter {param:?} of {node:?}: {message}")]
    Param {
        node: String,
        param: String,
        message: String,
    },
    #[error("{0}")]
    Invalid(String),
}

/// What a change touched, so the engine knows what to recompute.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Touched {
    pub comps: BTreeSet<CompId>,
    /// A change that may touch every composition (settings, assets).
    pub all: bool,
    /// Only UI data changed; nothing renders differently.
    pub ui_only: bool,
}

impl Project {
    pub fn comp(&self, id: &str) -> Result<&Composition, DocError> {
        self.compositions
            .get(id)
            .ok_or_else(|| DocError::NoComposition(id.into()))
    }

    fn comp_mut(&mut self, id: &str) -> Result<&mut Composition, DocError> {
        self.compositions
            .get_mut(id)
            .ok_or_else(|| DocError::NoComposition(id.into()))
    }

    /// Applies `op`, checking it against `registry`. On error nothing changes.
    pub fn apply(&mut self, op: DocOp, registry: &Registry) -> Result<Touched, DocError> {
        let mut touched = Touched::default();
        match op {
            DocOp::SetParam {
                comp,
                node,
                param,
                value,
            } => {
                let c = self.comp_mut(&comp)?;
                if let ParamValue::Link(from) = &value
                    && !c.nodes.contains_key(&from.node)
                {
                    return Err(DocError::NoNode(from.node.clone()));
                }
                let instance = c.nodes.get_mut(&node).ok_or_else(|| DocError::NoNode(node.clone()))?;
                if let (Some(def), ParamValue::Const(v)) = (registry.get(&instance.kind, instance.version), &value) {
                    let spec = def.meta().param_spec(&param).ok_or_else(|| DocError::Param {
                        node: node.clone(),
                        param: param.clone(),
                        message: "no such parameter".into(),
                    })?;
                    spec.check(v).map_err(|message| DocError::Param {
                        node: node.clone(),
                        param: param.clone(),
                        message,
                    })?;
                }
                instance.params.insert(param, value);
                touched.comps.insert(comp);
            }
            DocOp::ResetParam { comp, node, param } => {
                let c = self.comp_mut(&comp)?;
                c.nodes
                    .get_mut(&node)
                    .ok_or(DocError::NoNode(node))?
                    .params
                    .remove(&param);
                touched.comps.insert(comp);
            }
            DocOp::SetBypass { comp, node, bypass } => {
                self.comp_mut(&comp)?
                    .nodes
                    .get_mut(&node)
                    .ok_or(DocError::NoNode(node))?
                    .bypass = bypass;
                touched.comps.insert(comp);
            }
            DocOp::SetLabel { comp, node, label } => {
                self.comp_mut(&comp)?
                    .nodes
                    .get_mut(&node)
                    .ok_or(DocError::NoNode(node))?
                    .label = label;
                touched.ui_only = true;
            }
            DocOp::SetNodeUi { comp, node, ui } => {
                self.comp_mut(&comp)?
                    .nodes
                    .get_mut(&node)
                    .ok_or(DocError::NoNode(node))?
                    .ui = ui;
                touched.ui_only = true;
            }
            DocOp::AddNode { comp, id, node } => {
                if registry.get(&node.kind, node.version).is_none() && !registry.is_placeholder_ok() {
                    return Err(DocError::UnknownKind {
                        kind: node.kind,
                        version: node.version,
                    });
                }
                let c = self.comp_mut(&comp)?;
                if c.nodes.contains_key(&id) {
                    return Err(DocError::NodeExists(id));
                }
                c.nodes.insert(id, node);
                touched.comps.insert(comp);
            }
            DocOp::RemoveNode { comp, node } => {
                let c = self.comp_mut(&comp)?;
                if c.nodes.remove(&node).is_none() {
                    return Err(DocError::NoNode(node));
                }
                c.edges.retain(|e| e.from.node != node && e.to.node != node);
                c.outputs.retain(|o| o.node != node);
                for instance in c.nodes.values_mut() {
                    instance
                        .params
                        .retain(|_, v| !matches!(v, ParamValue::Link(from) if from.node == node));
                }
                touched.comps.insert(comp);
            }
            DocOp::Connect { comp, from, to } => {
                let c = self.comp_mut(&comp)?;
                let out_type = port_type(c, registry, &from, false)?;
                let in_type = port_type(c, registry, &to, true)?;
                if let (Some(a), Some(b)) = (out_type, in_type)
                    && a != b
                {
                    return Err(DocError::TypeMismatch {
                        from: format!("{}.{} ({a:?})", from.node, from.port),
                        to: format!("{}.{} ({b:?})", to.node, to.port),
                    });
                }
                if from.node == to.node || c.reaches(&to.node, &from.node) {
                    return Err(DocError::Cycle);
                }
                c.edges.retain(|e| e.to != to);
                c.edges.push(Edge { from, to });
                c.edges.sort_by(|a, b| a.to.cmp(&b.to));
                touched.comps.insert(comp);
            }
            DocOp::Disconnect { comp, to } => {
                self.comp_mut(&comp)?.edges.retain(|e| e.to != to);
                touched.comps.insert(comp);
            }
            DocOp::SetOutputs { comp, outputs } => {
                let c = self.comp_mut(&comp)?;
                for o in &outputs {
                    port_type(c, registry, o, false)?;
                }
                c.outputs = outputs;
                touched.comps.insert(comp);
            }
            DocOp::UpsertComposition { comp, composition } => {
                check_composition(&composition, registry)?;
                self.compositions.insert(comp.clone(), composition);
                touched.comps.insert(comp);
            }
            DocOp::RemoveComposition { comp } => {
                self.compositions
                    .remove(&comp)
                    .ok_or_else(|| DocError::NoComposition(comp.clone()))?;
                touched.comps.insert(comp);
            }
            DocOp::SetCompositionProps {
                comp,
                width,
                height,
                fps,
                duration,
                background,
            } => {
                if width == 0 || height == 0 || fps <= Rational::ZERO {
                    return Err(DocError::Invalid("a composition needs a size and a frame rate".into()));
                }
                let c = self.comp_mut(&comp)?;
                (c.width, c.height, c.fps, c.duration, c.background) = (width, height, fps, duration, background);
                touched.comps.insert(comp);
            }
            DocOp::SetTimeline { comp, timeline } => {
                self.comp_mut(&comp)?.timeline = timeline;
                touched.comps.insert(comp);
            }
            DocOp::SetOverride { comp, id, value } => {
                let c = self.comp_mut(&comp)?;
                match value {
                    Some(o) => {
                        c.overrides.insert(id, o);
                    }
                    None => {
                        c.overrides.remove(&id);
                    }
                }
                touched.comps.insert(comp);
            }
            DocOp::UpsertAsset { id, asset } => {
                self.assets.insert(id, asset);
                touched.all = true;
            }
            DocOp::RemoveAsset { id } => {
                self.assets.remove(&id);
                touched.all = true;
            }
            DocOp::SetSettings { settings } => {
                self.settings = settings;
                touched.all = true;
            }
            DocOp::SetMeta { meta } => {
                self.meta = meta;
                touched.ui_only = true;
            }
            DocOp::SetLibrary { library } => {
                self.library = library;
                touched.ui_only = true;
            }
            DocOp::SetExportProfile { name, profile } => {
                match profile {
                    Some(p) => {
                        self.export_profiles.insert(name, p);
                    }
                    None => {
                        self.export_profiles.remove(&name);
                    }
                }
                touched.ui_only = true;
            }
        }
        if !touched.comps.is_empty() || touched.all {
            touched.ui_only = false;
        }
        Ok(touched)
    }

    /// Applies a batch atomically: all of it or, on the first error, none of it.
    pub fn apply_all(&mut self, ops: Vec<DocOp>, registry: &Registry) -> Result<Touched, (usize, DocError)> {
        let mut next = self.clone();
        let mut touched = Touched {
            ui_only: true,
            ..Touched::default()
        };
        for (i, op) in ops.into_iter().enumerate() {
            let t = next.apply(op, registry).map_err(|e| (i, e))?;
            touched.comps.extend(t.comps);
            touched.all |= t.all;
            touched.ui_only &= t.ui_only;
        }
        *self = next;
        Ok(touched)
    }

    /// Checks every composition: known node types, existing ports, matching types, no cycles.
    pub fn check(&self, registry: &Registry) -> Result<(), DocError> {
        self.compositions
            .values()
            .try_for_each(|c| check_composition(c, registry))
    }
}

fn check_composition(c: &Composition, registry: &Registry) -> Result<(), DocError> {
    if c.width == 0 || c.height == 0 || c.fps <= Rational::ZERO {
        return Err(DocError::Invalid(format!(
            "composition {:?} needs a size and a frame rate",
            c.name
        )));
    }
    for e in &c.edges {
        let a = port_type(c, registry, &e.from, false)?;
        let b = port_type(c, registry, &e.to, true)?;
        if let (Some(a), Some(b)) = (a, b)
            && a != b
        {
            return Err(DocError::TypeMismatch {
                from: format!("{}.{}", e.from.node, e.from.port),
                to: format!("{}.{}", e.to.node, e.to.port),
            });
        }
    }
    // Kahn's algorithm: every node leaves the queue unless it is on a cycle.
    let mut indegree: BTreeMap<&str, usize> = c.nodes.keys().map(|k| (k.as_str(), 0)).collect();
    for e in &c.edges {
        *indegree.entry(e.to.node.as_str()).or_default() += 1;
    }
    let mut ready: Vec<&str> = indegree.iter().filter(|(_, d)| **d == 0).map(|(k, _)| *k).collect();
    let mut seen = 0;
    while let Some(node) = ready.pop() {
        seen += 1;
        for e in c.edges.iter().filter(|e| e.from.node == node) {
            let d = indegree.get_mut(e.to.node.as_str()).expect("edge target");
            *d -= 1;
            if *d == 0 {
                ready.push(e.to.node.as_str());
            }
        }
    }
    if seen != indegree.len() {
        return Err(DocError::Cycle);
    }
    Ok(())
}

/// The type of a port, or `None` for a node whose type the registry lacks (a placeholder).
fn port_type(
    c: &Composition,
    registry: &Registry,
    port: &PortRef,
    input: bool,
) -> Result<Option<crate::PortType>, DocError> {
    let instance = c
        .nodes
        .get(&port.node)
        .ok_or_else(|| DocError::NoNode(port.node.clone()))?;
    let Some(def) = registry.get(&instance.kind, instance.version) else {
        return Ok(None);
    };
    let meta = def.meta();
    let ports = if input { &meta.inputs } else { &meta.outputs };
    ports
        .iter()
        .find(|p| p.id == port.port)
        .map(|p| Some(p.ty))
        .ok_or_else(|| DocError::NoPort {
            node: port.node.clone(),
            port: port.port.clone(),
            side: if input { "input" } else { "output" },
        })
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MigrateError {
    #[error("not a project: {0}")]
    NotAProject(String),
    #[error("made by a newer version (format {0}, this build reads up to {SCHEMA_VERSION})")]
    TooNew(u32),
    #[error("node {node:?}: {message}")]
    Node { node: String, message: String },
}

/// Reads a project of any format version, migrating it to the current one, and brings each node's
/// parameters up to the version the registry has when the node asks for that.
pub fn migrate(mut json: Json, registry: &Registry) -> Result<Project, MigrateError> {
    let version = json
        .get("schema_version")
        .and_then(Json::as_u64)
        .ok_or_else(|| MigrateError::NotAProject("no schema_version".into()))? as u32;
    if version > SCHEMA_VERSION {
        return Err(MigrateError::TooNew(version));
    }
    // Format steps go here, oldest first: `if version < 2 { json = v1_to_v2(json) }`.
    let _ = &mut json;
    let mut project: Project = serde_json::from_value(json).map_err(|e| MigrateError::NotAProject(e.to_string()))?;
    project.schema_version = SCHEMA_VERSION;
    for comp in project.compositions.values_mut() {
        for (id, node) in &mut comp.nodes {
            // Nodes keep their version, and so their look, unless that version is gone.
            if registry.get(&node.kind, node.version).is_some() {
                continue;
            }
            let Some(latest) = registry.latest(&node.kind) else {
                continue;
            };
            let mut params: serde_json::Map<String, Json> = node
                .params
                .iter()
                .filter_map(|(k, v)| match v {
                    ParamValue::Const(c) => Some((k.clone(), c.clone())),
                    _ => None,
                })
                .collect();
            latest
                .migrate(node.version, &mut params)
                .map_err(|message| MigrateError::Node {
                    node: id.clone(),
                    message,
                })?;
            // Constants the migration dropped go; animated and linked values stay as they were.
            node.params
                .retain(|k, v| !matches!(v, ParamValue::Const(_)) || params.contains_key(k));
            for (k, v) in params {
                node.params.insert(k, ParamValue::Const(v));
            }
            node.version = latest.meta().version;
        }
    }
    Ok(project)
}
