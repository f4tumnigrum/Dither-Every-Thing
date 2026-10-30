//! The engine protocol (§12.3, §12.4): what the UI and the engine say to each other. These types
//! are the source of truth; `packages/protocol/src/generated` is generated from them by the tests
//! in `typescript.rs` (`DITHER_PROTOCOL_UPDATE=1 cargo test -p dither-engine protocol` rewrites it).
//!
//! Two channels per window, with no order between them:
//!
//! - **control**: JSON text. Requests `{id, method, params}`, answers `{id, result}` or
//!   `{id, error: {code, message}}`, events `{method, params}`. At most [`MAX_MESSAGE_BYTES`].
//! - **frames**: structured-cloned objects. Into the engine `{kind: "blob", id, bytes}`, the bytes
//!   of an asset that `asset/put` then registers; out of it `{kind: "frame", header, payload}`, a
//!   [`FrameHeader`] and its binary payload. The header also goes out on control as `view/frame`,
//!   for whoever shows timings.
//!
//! Because the channels keep no order, `asset/put` waits up to [`BLOB_WAIT_MS`] for its bytes, and
//! the UI matches frames to documents by `rev` and to views by `view` and `generation`.
//!
//! Protocol 2 replaced protocol 1's fixed recipe (`source/decode`, `view/render`, `view/cancel`)
//! with the node graph: documents, views and assets. Nothing of protocol 1 remains.

#[cfg(test)]
mod mirror;
#[cfg(test)]
mod typescript;

use dither_graph::doc::AssetKind;
use dither_graph::{DocOp, EvalError, NodeSchema, NodeTiming, PortRef, Project, Rational, ViewSpec};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
#[cfg(test)]
use ts_rs::TS;

/// Bumped whenever a message or a frame changes shape; `engine/hello` refuses any other.
pub const PROTOCOL: u32 = 2;
/// The largest control message either side sends.
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
/// The largest asset the engine accepts.
pub const MAX_BLOB_BYTES: usize = 256 * 1024 * 1024;
/// How long `asset/put` waits for bytes that have not arrived on the frame channel yet.
pub const BLOB_WAIT_MS: u32 = 10_000;

/// Every method, in the order the generated `Methods` lists them.
pub const METHODS: &[&str] = &[
    "engine/hello",
    "registry/list",
    "doc/set",
    "doc/patch",
    "view/open",
    "view/close",
    "asset/put",
    "asset/release",
    "cache/stats",
    "system/capabilities",
];

/// Every event the engine sends on control.
pub const EVENTS: &[&str] = &["view/frame", "view/failed", "engine/log"];

/// `engine/hello`: the first request. Any other protocol is refused with `bad_params`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct HelloParams {
    pub protocol: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct HelloResult {
    pub protocol: u32,
    /// The engine's version.
    pub version: String,
}

/// The parameters of methods that take none: `{}` or left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

/// A built-in palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct PaletteInfo {
    pub name: String,
    pub description: String,
    /// `#rrggbb` per color.
    pub colors: Vec<String>,
}

/// `registry/list`: every node type, for menus and parameter panels, and the built-in palettes.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(TS))]
pub struct RegistryList<'a> {
    #[cfg_attr(test, ts(as = "Vec<mirror::NodeSchema>"))]
    pub nodes: Vec<NodeSchema<'a>>,
    pub palettes: Vec<PaletteInfo>,
}

/// `doc/set`: the whole document, after connecting or loading. Views render it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct DocSetParams {
    pub rev: u64,
    #[cfg_attr(test, ts(as = "mirror::Project"))]
    pub project: Box<Project>,
}

/// `doc/patch`: typed changes, applied all or none. `rev` must be above the engine's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct DocPatchParams {
    pub rev: u64,
    #[cfg_attr(test, ts(as = "Vec<mirror::DocOp>"))]
    pub ops: Vec<DocOp>,
}

/// The answer to `doc/set` and `doc/patch`. A refused change leaves the document as it was;
/// `op` is the index of the operation at fault, or null when the batch as a whole was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DocResult {
    Applied { rev: u64 },
    Rejected { rev: u64, op: Option<u32>, message: String },
}

/// `view/open`: subscribes `view` to what `spec` shows, or changes what it shows. Frames follow
/// every change of the document that touches it, without being asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct ViewOpenParams {
    pub view: u32,
    #[cfg_attr(test, ts(as = "mirror::ViewSpec"))]
    pub spec: ViewSpec,
}

/// `view/close`: ends the subscription and cancels the view's running job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct ViewCloseParams {
    pub view: u32,
}

/// `asset/put`: registers the bytes sent on the frame channel as `{kind: "blob", id, bytes}` under
/// `id`, replacing what `id` held. Images are decoded here, once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct AssetPutParams {
    pub id: String,
    #[cfg_attr(test, ts(as = "mirror::AssetKind"))]
    pub kind: AssetKind,
    /// The file name; its extension tells palette files apart.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    /// The file format, such as `png`.
    pub format: String,
    pub alpha: bool,
    /// For an animated GIF, APNG or WebP, which plays as a video: its frames and how long they play.
    /// Left out for a still image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub motion: Option<Motion>,
}

/// How an animated image plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct Motion {
    pub frames: u32,
    #[cfg_attr(test, ts(as = "mirror::Rational"))]
    pub duration: Rational,
    /// The rate of its quickest frame, at most 60.
    #[cfg_attr(test, ts(as = "mirror::Rational"))]
    pub fps: Rational,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct AssetPutResult {
    pub id: String,
    /// BLAKE3 of the bytes, hex: what the document's asset entry stores.
    pub hash: String,
    pub bytes: u64,
    /// For image assets.
    pub image: Option<ImageInfo>,
}

/// `asset/release`: forgets `id`. Running jobs keep what they started with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(deny_unknown_fields)]
pub struct AssetReleaseParams {
    pub id: String,
}

/// `cache/stats`: the result cache every window shares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct CacheStats {
    pub entries: u64,
    pub bytes: u64,
    pub budget: u64,
    pub hits: u64,
    pub misses: u64,
    /// Distinct asset blobs held by any window.
    pub assets: u64,
}

/// `system/capabilities`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct SystemCapabilities {
    pub protocol: u32,
    pub version: String,
    /// Worker threads for jobs.
    pub threads: u32,
    pub gpu: bool,
    /// `std::env::consts::OS` and `ARCH`, such as `macos` and `aarch64`.
    pub os: String,
    pub arch: String,
    /// The `type`s a frame format may have.
    pub frame_formats: Vec<String>,
    /// Image files `asset/put` decodes.
    pub image_formats: Vec<String>,
    /// The expression language of `expr` parameters.
    pub expressions: String,
    pub max_message_bytes: u64,
    pub max_blob_bytes: u64,
}

/// A pen of a vector frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct VectorLayer {
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    /// Stroke width in composition pixels.
    pub width: f32,
}

/// Audio levels of a signal frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct AudioLevels {
    pub rms: f32,
    pub bands: Vec<f32>,
    pub onset: bool,
}

/// The value of a signal frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum SignalValue {
    Scalar(f64),
    Vector(Vec<f64>),
    /// `#rrggbb`.
    Color(String),
    Audio(AudioLevels),
}

/// What a frame's payload holds. Multi-byte numbers are little-endian; rows run top to bottom
/// without padding unless a stride says otherwise. `size` in the header is in the format's own
/// units (pixels, or cells for `char_grid`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrameFormat {
    /// A dithered result. Payload: `colors × 3` bytes of sRGB palette, then one index per pixel.
    Indexed8 { colors: u32 },
    /// Two colors, `[off, on]` as `#rrggbb`. Payload: rows of `stride` bytes, eight pixels a byte,
    /// most significant bit first.
    Bitmap1 { colors: [String; 2], stride: u32 },
    /// Masks and other single-channel data. Payload: a byte per pixel, 0 to 255 for 0 to 1.
    Gray8,
    /// Images. Payload: sRGB 8-bit RGBA, straight alpha, 4 bytes per pixel.
    Rgba8,
    /// Character cells. Payload: 12 bytes per cell: the code point with flags in the top 11
    /// bits, then foreground and background as `0xRRGGBB` (or palette indices with the indexed
    /// flag), each a u32. `atlas` names the glyph atlas (16 hex digits); `cell` is its cell size.
    CharGrid { atlas: String, cell: [u32; 2] },
    /// Paths and points in composition pixels. Payload, in order: `paths` records of 16 bytes
    /// (u32 first point, u32 point count, u16 layer, u8 closed, u8 unused, f32 width; 0 is the
    /// pen's width), `path_points` points of 8 bytes (f32 x, y), `points` points of 16 bytes
    /// (f32 x, y, radius, u16 color, u16 unused).
    Vector {
        width: f32,
        height: f32,
        paths: u32,
        path_points: u32,
        points: u32,
        layers: Vec<VectorLayer>,
    },
    /// A control value. No payload.
    Signal { value: SignalValue },
}

impl FrameFormat {
    /// The `type` names, as `system/capabilities` lists them.
    pub const NAMES: &[&str] = &["indexed8", "bitmap1", "gray8", "rgba8", "char_grid", "vector", "signal"];
}

/// A frame's header (§12.4), on the frame channel with its payload and on control as the
/// `view/frame` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct FrameHeader {
    pub view: u32,
    /// The job that made it; later generations of a view supersede earlier ones.
    pub generation: u64,
    /// The document revision it shows. Drop frames older than the one on screen.
    pub rev: u64,
    #[cfg_attr(test, ts(as = "mirror::Rational"))]
    pub time: Rational,
    /// The node output shown.
    #[cfg_attr(test, ts(as = "mirror::PortRef"))]
    pub target: PortRef,
    pub format: FrameFormat,
    pub size: [u32; 2],
    /// Composition pixels per frame pixel, on each side: enlarge by this much to show it.
    pub scale: u32,
    /// An intermediate result of a progressive node; a later frame of the same generation follows.
    pub partial: bool,
    /// A stateful node could not replay enough frames after a seek.
    pub approximate: bool,
    #[cfg_attr(test, ts(as = "Vec<mirror::NodeTiming>"))]
    pub timings: Vec<NodeTiming>,
}

/// `view/failed`: a view could not be rendered. `node` is the node to mark, when one is to blame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct ViewFailed {
    pub view: u32,
    pub generation: u64,
    pub rev: u64,
    pub node: Option<String>,
    pub message: String,
    #[cfg_attr(test, ts(as = "mirror::EvalError"))]
    pub error: EvalError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// `engine/log`: something the engine wants the app's log to hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct LogEvent {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Not a request: not JSON, too large, no id.
    BadMessage,
    UnknownMethod,
    BadParams,
    /// The request was fine but could not be done.
    Failed,
    /// No engine runs; the app answers this, not the engine.
    EngineUnavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(TS))]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

/// A parsed request.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Hello(HelloParams),
    RegistryList,
    DocSet(DocSetParams),
    DocPatch(DocPatchParams),
    ViewOpen(ViewOpenParams),
    ViewClose(ViewCloseParams),
    AssetPut(AssetPutParams),
    AssetRelease(AssetReleaseParams),
    CacheStats,
    Capabilities,
}

/// Why a message is not a request the engine can serve. With no `id` there is no one to answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub id: Option<u32>,
    pub code: ErrorCode,
    pub message: String,
}

impl Refusal {
    fn new(id: Option<u32>, code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            id,
            code,
            message: message.into(),
        }
    }
}

fn params<T: serde::de::DeserializeOwned>(id: u32, method: &str, value: Option<Json>) -> Result<T, Refusal> {
    let value = match value {
        None | Some(Json::Null) => Json::Object(serde_json::Map::new()),
        Some(v) => v,
    };
    serde_json::from_value(value).map_err(|e| Refusal::new(Some(id), ErrorCode::BadParams, format!("{method}: {e}")))
}

/// Reads one control message: strictly, so a field the engine does not know is an error.
pub fn parse(text: &str) -> Result<(u32, Call), Refusal> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(Refusal::new(None, ErrorCode::BadMessage, "message over 8 MB"));
    }
    let message: Json =
        serde_json::from_str(text).map_err(|e| Refusal::new(None, ErrorCode::BadMessage, e.to_string()))?;
    let Json::Object(mut message) = message else {
        return Err(Refusal::new(None, ErrorCode::BadMessage, "not an object"));
    };
    let id = message
        .get("id")
        .and_then(Json::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .ok_or_else(|| Refusal::new(None, ErrorCode::BadMessage, "a request needs an unsigned 32-bit id"))?;
    let method = match message.remove("method") {
        Some(Json::String(m)) => m,
        _ => {
            return Err(Refusal::new(
                Some(id),
                ErrorCode::BadMessage,
                "a request needs a method",
            ));
        }
    };
    if let Some(extra) = message.keys().find(|k| *k != "id" && *k != "params") {
        return Err(Refusal::new(
            Some(id),
            ErrorCode::BadMessage,
            format!("unknown field {extra:?}"),
        ));
    }
    let value = message.remove("params");
    let call = match method.as_str() {
        "engine/hello" => Call::Hello(params(id, &method, value)?),
        "registry/list" => params::<NoParams>(id, &method, value).map(|_| Call::RegistryList)?,
        "doc/set" => Call::DocSet(params(id, &method, value)?),
        "doc/patch" => Call::DocPatch(params(id, &method, value)?),
        "view/open" => Call::ViewOpen(params(id, &method, value)?),
        "view/close" => Call::ViewClose(params(id, &method, value)?),
        "asset/put" => Call::AssetPut(params(id, &method, value)?),
        "asset/release" => Call::AssetRelease(params(id, &method, value)?),
        "cache/stats" => params::<NoParams>(id, &method, value).map(|_| Call::CacheStats)?,
        "system/capabilities" => params::<NoParams>(id, &method, value).map(|_| Call::Capabilities)?,
        other => {
            return Err(Refusal::new(
                Some(id),
                ErrorCode::UnknownMethod,
                format!("no method {other:?}"),
            ));
        }
    };
    Ok((id, call))
}

/// `{id, result}`.
pub fn answer(id: u32, result: &impl Serialize) -> String {
    serde_json::json!({ "id": id, "result": result }).to_string()
}

/// `{id, error: {code, message}}`.
pub fn refuse(id: u32, code: ErrorCode, message: &str) -> String {
    serde_json::json!({ "id": id, "error": ErrorBody { code, message: message.into() } }).to_string()
}

/// `{method, params}`.
pub fn event(method: &str, params: &impl Serialize) -> String {
    debug_assert!(EVENTS.contains(&method), "{method} is not an event");
    serde_json::json!({ "method": method, "params": params }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(text: &str) -> (Option<u32>, ErrorCode) {
        let r = parse(text).unwrap_err();
        (r.id, r.code)
    }

    #[test]
    fn requests_parse_strictly() {
        assert_eq!(
            parse(r#"{"id":1,"method":"engine/hello","params":{"protocol":2}}"#),
            Ok((1, Call::Hello(HelloParams { protocol: 2 })))
        );
        assert_eq!(parse(r#"{"id":2,"method":"cache/stats"}"#), Ok((2, Call::CacheStats)));
        assert_eq!(
            parse(r#"{"id":2,"method":"registry/list","params":{}}"#),
            Ok((2, Call::RegistryList))
        );
        assert_eq!(refusal("{not json"), (None, ErrorCode::BadMessage));
        assert_eq!(refusal("[1]"), (None, ErrorCode::BadMessage));
        assert_eq!(refusal(r#"{"method":"cache/stats"}"#), (None, ErrorCode::BadMessage));
        assert_eq!(
            refusal(r#"{"id":-1,"method":"cache/stats"}"#),
            (None, ErrorCode::BadMessage)
        );
        assert_eq!(refusal(r#"{"id":3}"#), (Some(3), ErrorCode::BadMessage));
        assert_eq!(
            refusal(r#"{"id":3,"method":"view/render"}"#),
            (Some(3), ErrorCode::UnknownMethod)
        );
        assert_eq!(
            refusal(r#"{"id":3,"method":"cache/stats","params":{"x":1}}"#),
            (Some(3), ErrorCode::BadParams)
        );
        assert_eq!(
            refusal(r#"{"id":3,"method":"view/close","params":{"view":"1"}}"#),
            (Some(3), ErrorCode::BadParams)
        );
        assert_eq!(
            refusal(r#"{"id":3,"method":"view/close","params":{"view":1},"extra":true}"#),
            (Some(3), ErrorCode::BadMessage)
        );
        let huge = format!(
            r#"{{"id":1,"method":"x","params":"{}"}}"#,
            "a".repeat(MAX_MESSAGE_BYTES)
        );
        assert_eq!(refusal(&huge), (None, ErrorCode::BadMessage));
    }

    #[test]
    fn every_method_parses() {
        for method in METHODS {
            let r = parse(&format!(r#"{{"id":1,"method":"{method}","params":{{"nope":0}}}}"#));
            assert_eq!(r.unwrap_err().code, ErrorCode::BadParams, "{method}");
        }
    }

    #[test]
    fn answers_and_events() {
        assert_eq!(answer(4, &()), r#"{"id":4,"result":null}"#);
        assert_eq!(
            refuse(4, ErrorCode::BadParams, "no"),
            r#"{"error":{"code":"bad_params","message":"no"},"id":4}"#
        );
        let log = LogEvent {
            level: LogLevel::Warn,
            message: "m".into(),
        };
        assert_eq!(
            event("engine/log", &log),
            r#"{"method":"engine/log","params":{"level":"warn","message":"m"}}"#
        );
        let applied = serde_json::to_string(&DocResult::Applied { rev: 3 }).unwrap();
        assert_eq!(applied, r#"{"status":"applied","rev":3}"#);
    }
}
