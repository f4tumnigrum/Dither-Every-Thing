//! Copies of the `dither-graph` types the protocol carries, with the same serde shape, so ts-rs can
//! describe them without `dither-graph` depending on it. The tests below send real values through
//! each copy and back; any difference in shape fails them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use ts_rs::TS;

/// Seconds or frames per second as `[numerator, denominator]`, reduced, denominator positive.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, TS)]
pub struct Rational(pub i64, pub i64);

/// An output or input of a node.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PortRef {
    pub node: String,
    pub port: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Draft,
    #[default]
    Preview,
    Final,
}

/// What a view shows: a composition's first output, or `target`, at `time`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ViewSpec {
    pub comp: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub target: Option<PortRef>,
    /// 0 when left out.
    #[serde(default)]
    #[ts(optional)]
    pub time: Option<Rational>,
    /// `preview` when left out.
    #[serde(default)]
    #[ts(optional)]
    pub quality: Option<Quality>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PortType {
    Image,
    Mask,
    Indexed,
    Bitmap,
    Palette,
    ThresholdMap,
    Glyphs,
    CharGrid,
    Points,
    Paths,
    Signal,
    AudioFeatures,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PortSpec {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ty: PortType,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Spatial {
    Pointwise,
    Neighborhood { radius: u32 },
    Global,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Temporal {
    Stateless,
    Stateful { preroll: u32 },
    Window { past: u32, future: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Determinism {
    Exact,
    Seeded,
    BackendDependent,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Capabilities {
    pub spatial: Spatial,
    pub streamable: bool,
    pub temporal: Temporal,
    pub determinism: Determinism,
    pub progressive: bool,
    pub display_stage: bool,
    pub time_varying: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EnumOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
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

/// The kind of value a parameter holds, with its limits.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParamKind {
    Bool,
    Int { min: i64, max: i64 },
    Float { min: f64, max: f64, step: f64, log: bool },
    Enum { options: Vec<EnumOption> },
    Color,
    Vec2 { min: f64, max: f64 },
    Curve,
    Gradient,
    Palette,
    Asset { kinds: Vec<AssetKind> },
    String { multiline: bool },
    Seed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    None,
    Pixels,
    Percent,
    Degrees,
    Seconds,
    Millimeters,
    Stops,
    Lpi,
}

fn is_no_unit(u: &Unit) -> bool {
    *u == Unit::None
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    Slider,
    Knob,
    Dropdown,
    Segmented,
    CurveEditor,
    GradientEditor,
    Code,
    Hidden,
}

/// A parameter of a node: what the panel shows and what values it takes.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ParamSpec {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: ParamKind,
    pub default: Json,
    #[serde(default, skip_serializing_if = "is_no_unit")]
    pub unit: Unit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<Hint>,
    pub animatable: bool,
    /// False for display-only parameters, which stay out of cache keys.
    pub affects_output: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Shown only when parameter `[0]` has one of the values `[1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<(String, Vec<Json>)>,
}

/// A node type as the UI sees it: its latest version and every version still available.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NodeSchema {
    /// `family.name`.
    pub kind: String,
    pub version: u32,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
    pub params: Vec<ParamSpec>,
    pub caps: Capabilities,
    pub versions: Vec<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Interp {
    Step,
    #[default]
    Linear,
    Bezier {
        out: [f64; 2],
        r#in: [f64; 2],
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Keyframe {
    pub time: Rational,
    pub value: Json,
    /// `linear` when left out.
    #[serde(default)]
    #[ts(optional)]
    pub interp: Option<Interp>,
}

/// Where a parameter's value comes from: a constant, keyframes, a Rhai expression over `t`,
/// `frame`, `fps` and `param("node.param")`, or a signal output.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ParamValue {
    Const(Json),
    Keyed(Vec<Keyframe>),
    Expr(String),
    Link(PortRef),
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NodeInstance {
    pub kind: String,
    pub version: u32,
    #[serde(default)]
    #[ts(optional)]
    pub params: Option<BTreeMap<String, ParamValue>>,
    #[serde(default)]
    #[ts(optional)]
    pub bypass: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// UI-only data, never read by the engine.
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub ui: Json,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Edge {
    pub from: PortRef,
    pub to: PortRef,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Clip {
    pub asset: String,
    pub start: Rational,
    pub source_in: Rational,
    pub source_out: Rational,
    /// 1 when left out.
    #[serde(default)]
    #[ts(optional)]
    pub speed: Option<Rational>,
    #[serde(default)]
    #[ts(optional)]
    pub looped: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct Track {
    pub name: String,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct Timeline {
    pub tracks: Vec<Track>,
    pub markers: BTreeMap<String, Rational>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Override {
    pub node: String,
    pub blob: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Composition {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    pub duration: Rational,
    /// `#rrggbb`; black when left out.
    #[serde(default)]
    #[ts(optional)]
    pub background: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub nodes: Option<BTreeMap<String, NodeInstance>>,
    #[serde(default)]
    #[ts(optional)]
    pub edges: Option<Vec<Edge>>,
    /// What views show by default, first first.
    #[serde(default)]
    #[ts(optional)]
    pub outputs: Option<Vec<PortRef>>,
    #[serde(default)]
    #[ts(optional)]
    pub timeline: Option<Timeline>,
    #[serde(default)]
    #[ts(optional)]
    pub overrides: Option<BTreeMap<String, Override>>,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub layers: Json,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssetSource {
    Embedded,
    Linked { path: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Asset {
    pub kind: AssetKind,
    pub name: String,
    /// BLAKE3 of the contents, hex: what `asset/put` answers.
    pub hash: String,
    pub source: AssetSource,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub meta: Json,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct Settings {
    pub seed: u64,
    #[serde(default)]
    #[ts(optional)]
    pub canonical: Option<bool>,
    /// True when left out.
    #[serde(default)]
    #[ts(optional)]
    pub color_management: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct Meta {
    pub name: String,
    #[serde(default)]
    #[ts(optional)]
    pub app_version: Option<String>,
}

/// A project: what the UI holds and the engine mirrors.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Project {
    pub schema_version: u32,
    #[serde(default)]
    #[ts(optional)]
    pub meta: Option<Meta>,
    #[serde(default)]
    #[ts(optional)]
    pub settings: Option<Settings>,
    #[serde(default)]
    #[ts(optional)]
    pub assets: Option<BTreeMap<String, Asset>>,
    #[serde(default)]
    #[ts(optional)]
    pub compositions: Option<BTreeMap<String, Composition>>,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub library: Json,
    #[serde(default)]
    #[ts(optional)]
    pub export_profiles: Option<BTreeMap<String, Json>>,
}

/// A typed change to the document.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DocOp {
    SetParam {
        comp: String,
        node: String,
        param: String,
        value: ParamValue,
    },
    ResetParam {
        comp: String,
        node: String,
        param: String,
    },
    SetBypass {
        comp: String,
        node: String,
        bypass: bool,
    },
    SetLabel {
        comp: String,
        node: String,
        label: Option<String>,
    },
    SetNodeUi {
        comp: String,
        node: String,
        ui: Json,
    },
    AddNode {
        comp: String,
        id: String,
        node: NodeInstance,
    },
    RemoveNode {
        comp: String,
        node: String,
    },
    Connect {
        comp: String,
        from: PortRef,
        to: PortRef,
    },
    Disconnect {
        comp: String,
        to: PortRef,
    },
    SetOutputs {
        comp: String,
        outputs: Vec<PortRef>,
    },
    UpsertComposition {
        comp: String,
        composition: Composition,
    },
    RemoveComposition {
        comp: String,
    },
    SetCompositionProps {
        comp: String,
        width: u32,
        height: u32,
        fps: Rational,
        duration: Rational,
        background: String,
    },
    SetTimeline {
        comp: String,
        timeline: Timeline,
    },
    SetOverride {
        comp: String,
        id: String,
        value: Option<Override>,
    },
    UpsertAsset {
        id: String,
        asset: Asset,
    },
    RemoveAsset {
        id: String,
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

/// One node's share of an evaluation.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NodeTiming {
    pub node: String,
    pub kind: String,
    pub ms: f64,
    pub cached: bool,
}

/// Why an evaluation failed.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EvalError {
    Cancelled,
    NoComposition {
        comp: String,
    },
    NoOutput,
    NoNode {
        node: String,
    },
    UnknownKind {
        node: String,
        kind: String,
        version: u32,
    },
    NoPort {
        node: String,
        port: String,
    },
    MissingInput {
        node: String,
        port: String,
    },
    Param {
        node: String,
        param: String,
        message: String,
    },
    Node {
        node: String,
        message: String,
    },
    Panic {
        node: String,
        message: String,
    },
    Cycle {
        node: String,
    },
}

#[cfg(test)]
mod tests {
    use dither_graph::doc::{self, AssetKind as Kind};
    use dither_graph::param::{Interp as RealInterp, Keyframe as RealKeyframe};
    use dither_graph::{
        DocOp as RealDocOp, EvalError as RealError, NodeInstance as RealNode, ParamValue as RealValue,
        PortRef as RealPort, Project as RealProject, Quality as RealQuality, Rational as RealRational,
        ViewSpec as RealView,
    };
    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;

    /// Sends `value` through the copy `M` and back, which must change nothing.
    fn same<T: Serialize, M: Serialize + DeserializeOwned>(value: &T) {
        let real = serde_json::to_value(value).unwrap();
        let copy: M = serde_json::from_value(real.clone()).unwrap_or_else(|e| panic!("{e}: {real}"));
        assert_eq!(serde_json::to_value(&copy).unwrap(), real);
    }

    fn port(node: &str, p: &str) -> RealPort {
        RealPort::new(node, p)
    }

    fn sample_project() -> RealProject {
        let mut node = RealNode::new("halftone.dither", 1).with("palette", json!("gameboy"));
        node.label = Some("Dither".into());
        node.ui = json!({"x": 1});
        node.bypass = true;
        node.params.insert(
            "threshold".into(),
            RealValue::Keyed(vec![
                RealKeyframe {
                    time: RealRational::ZERO,
                    value: json!(0.25),
                    interp: RealInterp::Step,
                },
                RealKeyframe {
                    time: RealRational::new(1, 2).unwrap(),
                    value: json!(0.5),
                    interp: RealInterp::Bezier {
                        out: [0.1, 0.2],
                        r#in: [0.3, 0.4],
                    },
                },
            ]),
        );
        node.params.insert("strength".into(), RealValue::Expr("t".into()));
        node.params
            .insert("spread".into(), RealValue::Link(port("lfo", "value")));
        let mut comp = doc::Composition::new("Main", 64, 32);
        comp.nodes.insert("dither".into(), node);
        comp.nodes.insert("image".into(), RealNode::new("source.image", 1));
        comp.edges.push(doc::Edge {
            from: port("image", "image"),
            to: port("dither", "image"),
        });
        comp.outputs.push(port("dither", "indexed"));
        comp.layers = json!([1]);
        comp.timeline.markers.insert("start".into(), RealRational::ZERO);
        comp.timeline.tracks.push(doc::Track {
            name: "v".into(),
            clips: vec![doc::Clip {
                asset: "a".into(),
                start: RealRational::ZERO,
                source_in: RealRational::ZERO,
                source_out: RealRational::ONE,
                speed: RealRational::ONE,
                looped: true,
            }],
        });
        comp.overrides.insert(
            "o".into(),
            doc::Override {
                node: "dither".into(),
                blob: "b".into(),
            },
        );
        let mut project = RealProject::default();
        project.compositions.insert("main".into(), comp);
        project.assets.insert(
            "photo".into(),
            doc::Asset {
                kind: Kind::Image,
                name: "photo.png".into(),
                hash: "00".into(),
                source: doc::AssetSource::Linked { path: "p.png".into() },
                meta: json!({"w": 1}),
            },
        );
        project.assets.insert(
            "pal".into(),
            doc::Asset {
                kind: Kind::Palette,
                name: "pal.gpl".into(),
                hash: "01".into(),
                source: doc::AssetSource::Embedded,
                meta: json!(null),
            },
        );
        project.library = json!({"presets": []});
        project.export_profiles.insert("png".into(), json!({"scale": 2}));
        project
    }

    #[test]
    fn projects_and_views() {
        same::<_, Project>(&sample_project());
        same::<_, Project>(&RealProject::default());
        for quality in [RealQuality::Draft, RealQuality::Preview, RealQuality::Final] {
            same::<_, ViewSpec>(&RealView {
                comp: "main".into(),
                target: Some(port("a", "b")),
                time: RealRational::new(3, 2).unwrap(),
                quality,
            });
        }
    }

    #[test]
    fn every_doc_op() {
        let project = sample_project();
        let comp = project.compositions["main"].clone();
        let asset = project.assets["photo"].clone();
        let c = || "main".to_owned();
        let n = || "dither".to_owned();
        let ops = vec![
            RealDocOp::SetParam {
                comp: c(),
                node: n(),
                param: "p".into(),
                value: RealValue::Const(json!(1)),
            },
            RealDocOp::ResetParam {
                comp: c(),
                node: n(),
                param: "p".into(),
            },
            RealDocOp::SetBypass {
                comp: c(),
                node: n(),
                bypass: true,
            },
            RealDocOp::SetLabel {
                comp: c(),
                node: n(),
                label: None,
            },
            RealDocOp::SetNodeUi {
                comp: c(),
                node: n(),
                ui: json!({"x": 2}),
            },
            RealDocOp::AddNode {
                comp: c(),
                id: "x".into(),
                node: comp.nodes["dither"].clone(),
            },
            RealDocOp::RemoveNode { comp: c(), node: n() },
            RealDocOp::Connect {
                comp: c(),
                from: port("a", "b"),
                to: port("c", "d"),
            },
            RealDocOp::Disconnect {
                comp: c(),
                to: port("c", "d"),
            },
            RealDocOp::SetOutputs {
                comp: c(),
                outputs: vec![port("a", "b")],
            },
            RealDocOp::UpsertComposition {
                comp: c(),
                composition: comp.clone(),
            },
            RealDocOp::RemoveComposition { comp: c() },
            RealDocOp::SetCompositionProps {
                comp: c(),
                width: 1,
                height: 2,
                fps: RealRational::from_int(24),
                duration: RealRational::from_int(3),
                background: "#000000".into(),
            },
            RealDocOp::SetTimeline {
                comp: c(),
                timeline: comp.timeline.clone(),
            },
            RealDocOp::SetOverride {
                comp: c(),
                id: "o".into(),
                value: Some(comp.overrides["o"].clone()),
            },
            RealDocOp::UpsertAsset {
                id: "photo".into(),
                asset,
            },
            RealDocOp::RemoveAsset { id: "photo".into() },
            RealDocOp::SetSettings {
                settings: project.settings.clone(),
            },
            RealDocOp::SetMeta {
                meta: project.meta.clone(),
            },
            RealDocOp::SetLibrary { library: json!([]) },
            RealDocOp::SetExportProfile {
                name: "png".into(),
                profile: None,
            },
        ];
        for op in &ops {
            same::<_, DocOp>(op);
        }
    }

    #[test]
    fn every_eval_error() {
        let s = || "x".to_owned();
        let errors = [
            RealError::Cancelled,
            RealError::NoComposition { comp: s() },
            RealError::NoOutput,
            RealError::NoNode { node: s() },
            RealError::UnknownKind {
                node: s(),
                kind: s(),
                version: 2,
            },
            RealError::NoPort { node: s(), port: s() },
            RealError::MissingInput { node: s(), port: s() },
            RealError::Param {
                node: s(),
                param: s(),
                message: s(),
            },
            RealError::Node {
                node: s(),
                message: s(),
            },
            RealError::Panic {
                node: s(),
                message: s(),
            },
            RealError::Cycle { node: s() },
        ];
        for e in &errors {
            same::<_, EvalError>(e);
        }
        same::<_, NodeTiming>(&dither_graph::NodeTiming {
            node: s(),
            kind: s(),
            ms: 1.5,
            cached: true,
        });
    }

    #[test]
    fn the_whole_registry() {
        let registry = dither_nodes::builtins();
        for schema in registry.schema() {
            same::<_, NodeSchema>(&schema);
        }
        // Parameter kinds and modifiers the built-in nodes may not use yet.
        use dither_graph::param::{Hint as RealHint, Unit as RealUnit};
        let specs = [
            dither_graph::ParamSpec::bool("b", "B", true).hint(RealHint::Knob),
            dither_graph::ParamSpec::int("i", "I", 1, 0, 9).unit(RealUnit::Lpi),
            dither_graph::ParamSpec::float("f", "F", 1.0, 0.0, 9.0).log().group("g"),
            dither_graph::ParamSpec::names("e", "E", "a", &["a", "b"]).when("b", &[json!(true)]),
            dither_graph::ParamSpec::color("c", "C", dither_color::Rgb8::WHITE).display_only(),
            dither_graph::ParamSpec::vec2("v", "V", [0.0, 0.0], -1.0, 1.0),
            dither_graph::ParamSpec::curve("cu", "Cu"),
            dither_graph::ParamSpec::gradient("g", "G", &[(0.0, dither_color::Rgb8::BLACK)]),
            dither_graph::ParamSpec::palette("p", "P", "1bit"),
            dither_graph::ParamSpec::asset("a", "A", &[Kind::Image, Kind::Font]),
            dither_graph::ParamSpec::string("s", "S", "", true).describe("d"),
            dither_graph::ParamSpec::seed("sd", "Sd"),
        ];
        for spec in &specs {
            same::<_, ParamSpec>(spec);
        }
        use dither_graph::node::{Capabilities as Caps, Determinism as RealDet};
        let mut caps = Caps::neighborhood(2).stateful(3).progressive();
        caps.determinism = RealDet::BackendDependent;
        caps.temporal = dither_graph::Temporal::Window { past: 1, future: 2 };
        same::<_, Capabilities>(&caps);
        same::<_, Capabilities>(&Caps::GLOBAL.seeded().display_stage().time_varying());
    }
}
