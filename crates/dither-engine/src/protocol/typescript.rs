//! Generates `packages/protocol/src/generated/protocol.ts` from the protocol types, and fails when
//! the file there is stale. `DITHER_PROTOCOL_UPDATE=1 cargo test -p dither-engine protocol` writes
//! it. The comparison ignores formatting, so Prettier may reformat the file freely.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use ts_rs::{Config, TS};

use super::mirror;
use super::*;

const HEADER: &str = "\
// Generated from crates/dither-engine/src/protocol by its tests: do not edit. Change the Rust types,
// then run `DITHER_PROTOCOL_UPDATE=1 cargo test -p dither-engine protocol` and format the result.
";

/// Methods with their parameter and result types.
const METHOD_TYPES: &[(&str, &str, &str)] = &[
    ("engine/hello", "HelloParams", "HelloResult"),
    ("registry/list", "NoParams", "RegistryList"),
    ("doc/set", "DocSetParams", "DocResult"),
    ("doc/patch", "DocPatchParams", "DocResult"),
    ("view/open", "ViewOpenParams", "null"),
    ("view/close", "ViewCloseParams", "null"),
    ("asset/put", "AssetPutParams", "AssetPutResult"),
    ("asset/release", "AssetReleaseParams", "null"),
    ("cache/stats", "NoParams", "CacheStats"),
    ("system/capabilities", "NoParams", "SystemCapabilities"),
];

const EVENT_TYPES: &[(&str, &str)] = &[
    ("view/frame", "FrameHeader"),
    ("view/failed", "ViewFailed"),
    ("engine/log", "LogEvent"),
];

struct Out {
    cfg: Config,
    text: String,
    declared: BTreeSet<String>,
    used: BTreeSet<String>,
}

impl Out {
    fn add<T: TS + 'static + ?Sized>(&mut self) {
        if let Some(docs) = T::docs() {
            self.text.push_str(&docs);
        }
        let decl = T::decl(&self.cfg);
        let _ = writeln!(self.text, "export {decl}\n");
        self.declared.insert(T::ident(&self.cfg));
        self.used
            .extend(T::dependencies(&self.cfg).into_iter().map(|d| d.ts_name));
    }
}

fn generate() -> String {
    let mut out = Out {
        cfg: Config::new().with_large_int("number"),
        text: HEADER.to_owned(),
        declared: BTreeSet::new(),
        used: BTreeSet::new(),
    };
    let _ = write!(
        out.text,
        "\nexport const PROTOCOL = {PROTOCOL};\n\
         export const MAX_MESSAGE_BYTES = {MAX_MESSAGE_BYTES};\n\
         export const MAX_BLOB_BYTES = {MAX_BLOB_BYTES};\n\
         export const BLOB_WAIT_MS = {BLOB_WAIT_MS};\n\
         export const METHODS = {:?} as const;\n\
         export const EVENTS = {:?} as const;\n\
         export const FRAME_FORMATS = {:?} as const;\n\n",
        METHODS,
        EVENTS,
        FrameFormat::NAMES,
    );

    out.add::<serde_json::Value>();
    // The document, from dither-graph.
    out.add::<mirror::Rational>();
    out.add::<mirror::PortRef>();
    out.add::<mirror::Quality>();
    out.add::<mirror::ViewSpec>();
    out.add::<mirror::AssetKind>();
    out.add::<mirror::AssetSource>();
    out.add::<mirror::Asset>();
    out.add::<mirror::Interp>();
    out.add::<mirror::Keyframe>();
    out.add::<mirror::ParamValue>();
    out.add::<mirror::NodeInstance>();
    out.add::<mirror::Edge>();
    out.add::<mirror::Clip>();
    out.add::<mirror::Track>();
    out.add::<mirror::Timeline>();
    out.add::<mirror::Override>();
    out.add::<mirror::Composition>();
    out.add::<mirror::Settings>();
    out.add::<mirror::Meta>();
    out.add::<mirror::Project>();
    out.add::<mirror::DocOp>();
    // Node types.
    out.add::<mirror::PortType>();
    out.add::<mirror::PortSpec>();
    out.add::<mirror::Spatial>();
    out.add::<mirror::Temporal>();
    out.add::<mirror::Determinism>();
    out.add::<mirror::Capabilities>();
    out.add::<mirror::EnumOption>();
    out.add::<mirror::ParamKind>();
    out.add::<mirror::Unit>();
    out.add::<mirror::Hint>();
    out.add::<mirror::ParamSpec>();
    out.add::<mirror::NodeSchema>();
    out.add::<mirror::NodeTiming>();
    out.add::<mirror::EvalError>();
    // Requests and answers.
    out.add::<HelloParams>();
    out.add::<HelloResult>();
    out.add::<NoParams>();
    out.add::<PaletteInfo>();
    out.add::<RegistryList<'static>>();
    out.add::<DocSetParams>();
    out.add::<DocPatchParams>();
    out.add::<DocResult>();
    out.add::<ViewOpenParams>();
    out.add::<ViewCloseParams>();
    out.add::<AssetPutParams>();
    out.add::<Motion>();
    out.add::<ImageInfo>();
    out.add::<AssetPutResult>();
    out.add::<AssetReleaseParams>();
    out.add::<CacheStats>();
    out.add::<SystemCapabilities>();
    out.add::<ErrorCode>();
    out.add::<ErrorBody>();
    // Frames and events.
    out.add::<VectorLayer>();
    out.add::<AudioLevels>();
    out.add::<SignalValue>();
    out.add::<FrameFormat>();
    out.add::<FrameHeader>();
    out.add::<ViewFailed>();
    out.add::<LogLevel>();
    out.add::<LogEvent>();

    let missing: Vec<&String> = out.used.difference(&out.declared).collect();
    assert!(missing.is_empty(), "types used but not declared: {missing:?}");

    out.text
        .push_str("/** Each method's parameters and result. */\nexport interface Methods {\n");
    for (method, params, result) in METHOD_TYPES {
        let _ = writeln!(out.text, "  {method:?}: {{ params: {params}; result: {result} }};");
    }
    out.text
        .push_str("}\n\n/** Each event's parameters. */\nexport interface Events {\n");
    for (event, params) in EVENT_TYPES {
        let _ = writeln!(out.text, "  {event:?}: {params};");
    }
    out.text.push_str("}\n");
    out.text
}

/// `text` without what Prettier changes: spacing, quotes, separators and leading `|`s.
fn canonical(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';') {
            continue;
        }
        if c == '|' && out.ends_with(['=', '(', ':', '<', '[', '{', '|']) {
            continue;
        }
        out.push(c);
    }
    out
}

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/protocol/src/generated/protocol.ts")
}

#[test]
fn every_method_and_event_has_types() {
    let methods: Vec<&str> = METHOD_TYPES.iter().map(|m| m.0).collect();
    assert_eq!(methods, METHODS);
    let events: Vec<&str> = EVENT_TYPES.iter().map(|e| e.0).collect();
    assert_eq!(events, EVENTS);
}

#[test]
fn canonical_forms_ignore_formatting() {
    let raw = r#"type A = { "type": "a", x: number, } | { "type": "b" };"#;
    let pretty = "type A =\n  | { type: \"a\"; x: number }\n  | { type: \"b\" };";
    assert_eq!(canonical(raw), canonical(pretty));
    assert_ne!(
        canonical(raw),
        canonical("type A = { type: \"a\"; y: number } | { type: \"b\" };")
    );
}

#[test]
fn typescript_is_up_to_date() {
    let generated = generate();
    let path = path();
    if std::env::var_os("DITHER_PROTOCOL_UPDATE").is_some() {
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create the directory");
        std::fs::write(&path, &generated).expect("write the generated types");
        return;
    }
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        canonical(&current) == canonical(&generated),
        "{} is stale: run `DITHER_PROTOCOL_UPDATE=1 cargo test -p dither-engine protocol`, then format it",
        path.display()
    );
}
