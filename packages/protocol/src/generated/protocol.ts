// Generated from crates/dither-engine/src/protocol by its tests: do not edit. Change the Rust types,
// then run `DITHER_PROTOCOL_UPDATE=1 cargo test -p dither-engine protocol` and format the result.

export const PROTOCOL = 2;
export const MAX_MESSAGE_BYTES = 8388608;
export const MAX_BLOB_BYTES = 268435456;
export const BLOB_WAIT_MS = 10000;
export const METHODS = [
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
] as const;
export const EVENTS = ["view/frame", "view/failed", "engine/log"] as const;
export const FRAME_FORMATS = ["indexed8", "bitmap1", "gray8", "rgba8", "char_grid", "vector", "signal"] as const;

export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;

/**
 * Seconds or frames per second as `[numerator, denominator]`, reduced, denominator positive.
 */
export type Rational = [number, number];

/**
 * An output or input of a node.
 */
export type PortRef = { node: string; port: string };

export type Quality = "draft" | "preview" | "final";

/**
 * What a view shows: a composition's first output, or `target`, at `time`.
 */
export type ViewSpec = {
  comp: string;
  target?: PortRef | null;
  /**
   * 0 when left out.
   */
  time?: Rational;
  /**
   * `preview` when left out.
   */
  quality?: Quality;
};

export type AssetKind =
  "image" | "video" | "audio" | "font" | "palette" | "lut" | "threshold_map" | "glyphs" | "patterns" | "model" | "blob";

export type AssetSource = { type: "embedded" } | { type: "linked"; path: string };

export type Asset = {
  kind: AssetKind;
  name: string;
  /**
   * BLAKE3 of the contents, hex: what `asset/put` answers.
   */
  hash: string;
  source: AssetSource;
  meta?: JsonValue;
};

export type Interp =
  { type: "step" } | { type: "linear" } | { type: "bezier"; out: [number, number]; in: [number, number] };

export type Keyframe = {
  time: Rational;
  value: JsonValue;
  /**
   * `linear` when left out.
   */
  interp?: Interp;
};

/**
 * Where a parameter's value comes from: a constant, keyframes, a Rhai expression over `t`,
 * `frame`, `fps` and `param("node.param")`, or a signal output.
 */
export type ParamValue = { const: JsonValue } | { keyed: Array<Keyframe> } | { expr: string } | { link: PortRef };

export type NodeInstance = {
  kind: string;
  version: number;
  params?: { [key in string]: ParamValue };
  bypass?: boolean;
  label?: string | null;
  /**
   * UI-only data, never read by the engine.
   */
  ui?: JsonValue;
};

export type Edge = { from: PortRef; to: PortRef };

export type Clip = {
  asset: string;
  start: Rational;
  source_in: Rational;
  source_out: Rational;
  /**
   * 1 when left out.
   */
  speed?: Rational;
  looped?: boolean;
};

export type Track = { name: string; clips: Array<Clip> };

export type Timeline = { tracks: Array<Track>; markers: { [key in string]: Rational } };

export type Override = { node: string; blob: string };

export type Composition = {
  name: string;
  width: number;
  height: number;
  fps: Rational;
  duration: Rational;
  /**
   * `#rrggbb`; black when left out.
   */
  background?: string;
  nodes?: { [key in string]: NodeInstance };
  edges?: Array<Edge>;
  /**
   * What views show by default, first first.
   */
  outputs?: Array<PortRef>;
  timeline?: Timeline;
  overrides?: { [key in string]: Override };
  layers?: JsonValue;
};

export type Settings = {
  seed: number;
  canonical?: boolean;
  /**
   * True when left out.
   */
  color_management?: boolean;
};

export type Meta = { name: string; app_version?: string };

/**
 * A project: what the UI holds and the engine mirrors.
 */
export type Project = {
  schema_version: number;
  meta?: Meta;
  settings?: Settings;
  assets?: { [key in string]: Asset };
  compositions?: { [key in string]: Composition };
  library?: JsonValue;
  export_profiles?: { [key in string]: JsonValue };
};

/**
 * A typed change to the document.
 */
export type DocOp =
  | { op: "set_param"; comp: string; node: string; param: string; value: ParamValue }
  | { op: "reset_param"; comp: string; node: string; param: string }
  | { op: "set_bypass"; comp: string; node: string; bypass: boolean }
  | { op: "set_label"; comp: string; node: string; label: string | null }
  | { op: "set_node_ui"; comp: string; node: string; ui: JsonValue }
  | { op: "add_node"; comp: string; id: string; node: NodeInstance }
  | { op: "remove_node"; comp: string; node: string }
  | { op: "connect"; comp: string; from: PortRef; to: PortRef }
  | { op: "disconnect"; comp: string; to: PortRef }
  | { op: "set_outputs"; comp: string; outputs: Array<PortRef> }
  | { op: "upsert_composition"; comp: string; composition: Composition }
  | { op: "remove_composition"; comp: string }
  | {
      op: "set_composition_props";
      comp: string;
      width: number;
      height: number;
      fps: Rational;
      duration: Rational;
      background: string;
    }
  | { op: "set_timeline"; comp: string; timeline: Timeline }
  | { op: "set_override"; comp: string; id: string; value: Override | null }
  | { op: "upsert_asset"; id: string; asset: Asset }
  | { op: "remove_asset"; id: string }
  | { op: "set_settings"; settings: Settings }
  | { op: "set_meta"; meta: Meta }
  | { op: "set_library"; library: JsonValue }
  | { op: "set_export_profile"; name: string; profile: JsonValue | null };

export type PortType =
  | "image"
  | "mask"
  | "indexed"
  | "bitmap"
  | "palette"
  | "threshold_map"
  | "glyphs"
  | "char_grid"
  | "points"
  | "paths"
  | "signal"
  | "audio_features";

export type PortSpec = { id: string; label: string; type: PortType; optional: boolean };

export type Spatial = { type: "pointwise" } | { type: "neighborhood"; radius: number } | { type: "global" };

export type Temporal =
  { type: "stateless" } | { type: "stateful"; preroll: number } | { type: "window"; past: number; future: number };

export type Determinism = "exact" | "seeded" | "backend_dependent";

export type Capabilities = {
  spatial: Spatial;
  streamable: boolean;
  temporal: Temporal;
  determinism: Determinism;
  progressive: boolean;
  display_stage: boolean;
  time_varying: boolean;
};

export type EnumOption = { value: string; label: string };

/**
 * The kind of value a parameter holds, with its limits.
 */
export type ParamKind =
  | { type: "bool" }
  | { type: "int"; min: number; max: number }
  | { type: "float"; min: number; max: number; step: number; log: boolean }
  | { type: "enum"; options: Array<EnumOption> }
  | { type: "color" }
  | { type: "vec2"; min: number; max: number }
  | { type: "curve" }
  | { type: "gradient" }
  | { type: "palette" }
  | { type: "asset"; kinds: Array<AssetKind> }
  | { type: "string"; multiline: boolean }
  | { type: "seed" };

export type Unit = "none" | "pixels" | "percent" | "degrees" | "seconds" | "millimeters" | "stops" | "lpi";

export type Hint =
  "slider" | "knob" | "dropdown" | "segmented" | "curve_editor" | "gradient_editor" | "code" | "hidden";

/**
 * A parameter of a node: what the panel shows and what values it takes.
 */
export type ParamSpec = {
  id: string;
  label: string;
  default: JsonValue;
  unit?: Unit;
  hint?: Hint | null;
  animatable: boolean;
  /**
   * False for display-only parameters, which stay out of cache keys.
   */
  affects_output: boolean;
  group?: string | null;
  description?: string;
  /**
   * Shown only when parameter `[0]` has one of the values `[1]`.
   */
  visible_when?: [string, Array<JsonValue>] | null;
} & (
  | { type: "bool" }
  | { type: "int"; min: number; max: number }
  | { type: "float"; min: number; max: number; step: number; log: boolean }
  | { type: "enum"; options: Array<EnumOption> }
  | { type: "color" }
  | { type: "vec2"; min: number; max: number }
  | { type: "curve" }
  | { type: "gradient" }
  | { type: "palette" }
  | { type: "asset"; kinds: Array<AssetKind> }
  | { type: "string"; multiline: boolean }
  | { type: "seed" }
);

/**
 * A node type as the UI sees it: its latest version and every version still available.
 */
export type NodeSchema = {
  /**
   * `family.name`.
   */
  kind: string;
  version: number;
  label: string;
  description?: string;
  inputs: Array<PortSpec>;
  outputs: Array<PortSpec>;
  params: Array<ParamSpec>;
  caps: Capabilities;
  versions: Array<number>;
};

/**
 * One node's share of an evaluation.
 */
export type NodeTiming = { node: string; kind: string; ms: number; cached: boolean };

/**
 * Why an evaluation failed.
 */
export type EvalError =
  | { type: "cancelled" }
  | { type: "no_composition"; comp: string }
  | { type: "no_output" }
  | { type: "no_node"; node: string }
  | { type: "unknown_kind"; node: string; kind: string; version: number }
  | { type: "no_port"; node: string; port: string }
  | { type: "missing_input"; node: string; port: string }
  | { type: "param"; node: string; param: string; message: string }
  | { type: "node"; node: string; message: string }
  | { type: "panic"; node: string; message: string }
  | { type: "cycle"; node: string };

/**
 * `engine/hello`: the first request. Any other protocol is refused with `bad_params`.
 */
export type HelloParams = { protocol: number };

export type HelloResult = {
  protocol: number;
  /**
   * The engine's version.
   */
  version: string;
};

/**
 * The parameters of methods that take none: `{}` or left out.
 */
export type NoParams = Record<symbol, never>;

/**
 * A built-in palette.
 */
export type PaletteInfo = {
  name: string;
  description: string;
  /**
   * `#rrggbb` per color.
   */
  colors: Array<string>;
};

/**
 * `registry/list`: every node type, for menus and parameter panels, and the built-in palettes.
 */
export type RegistryList = { nodes: Array<NodeSchema>; palettes: Array<PaletteInfo> };

/**
 * `doc/set`: the whole document, after connecting or loading. Views render it.
 */
export type DocSetParams = { rev: number; project: Project };

/**
 * `doc/patch`: typed changes, applied all or none. `rev` must be above the engine's.
 */
export type DocPatchParams = { rev: number; ops: Array<DocOp> };

/**
 * The answer to `doc/set` and `doc/patch`. A refused change leaves the document as it was;
 * `op` is the index of the operation at fault, or null when the batch as a whole was.
 */
export type DocResult =
  { status: "applied"; rev: number } | { status: "rejected"; rev: number; op: number | null; message: string };

/**
 * `view/open`: subscribes `view` to what `spec` shows, or changes what it shows. Frames follow
 * every change of the document that touches it, without being asked for.
 */
export type ViewOpenParams = { view: number; spec: ViewSpec };

/**
 * `view/close`: ends the subscription and cancels the view's running job.
 */
export type ViewCloseParams = { view: number };

/**
 * `asset/put`: registers the bytes sent on the frame channel as `{kind: "blob", id, bytes}` under
 * `id`, replacing what `id` held. Images are decoded here, once.
 */
export type AssetPutParams = {
  id: string;
  kind: AssetKind;
  /**
   * The file name; its extension tells palette files apart.
   */
  name: string;
};

/**
 * How an animated image plays.
 */
export type Motion = {
  frames: number;
  duration: Rational;
  /**
   * The rate of its quickest frame, at most 60.
   */
  fps: Rational;
};

export type ImageInfo = {
  width: number;
  height: number;
  /**
   * The file format, such as `png`.
   */
  format: string;
  alpha: boolean;
  /**
   * For an animated GIF, APNG or WebP, which plays as a video: its frames and how long they play.
   * Left out for a still image.
   */
  motion?: Motion;
};

export type AssetPutResult = {
  id: string;
  /**
   * BLAKE3 of the bytes, hex: what the document's asset entry stores.
   */
  hash: string;
  bytes: number;
  /**
   * For image assets.
   */
  image: ImageInfo | null;
};

/**
 * `asset/release`: forgets `id`. Running jobs keep what they started with.
 */
export type AssetReleaseParams = { id: string };

/**
 * `cache/stats`: the result cache every window shares.
 */
export type CacheStats = {
  entries: number;
  bytes: number;
  budget: number;
  hits: number;
  misses: number;
  /**
   * Distinct asset blobs held by any window.
   */
  assets: number;
};

/**
 * `system/capabilities`.
 */
export type SystemCapabilities = {
  protocol: number;
  version: string;
  /**
   * Worker threads for jobs.
   */
  threads: number;
  gpu: boolean;
  /**
   * `std::env::consts::OS` and `ARCH`, such as `macos` and `aarch64`.
   */
  os: string;
  arch: string;
  /**
   * The `type`s a frame format may have.
   */
  frame_formats: Array<string>;
  /**
   * Image files `asset/put` decodes.
   */
  image_formats: Array<string>;
  /**
   * The expression language of `expr` parameters.
   */
  expressions: string;
  max_message_bytes: number;
  max_blob_bytes: number;
};

export type ErrorCode = "bad_message" | "unknown_method" | "bad_params" | "failed" | "engine_unavailable";

export type ErrorBody = { code: ErrorCode; message: string };

/**
 * A pen of a vector frame.
 */
export type VectorLayer = {
  name: string;
  /**
   * `#rrggbb`.
   */
  color: string;
  /**
   * Stroke width in composition pixels.
   */
  width: number;
};

/**
 * Audio levels of a signal frame.
 */
export type AudioLevels = { rms: number; bands: Array<number>; onset: boolean };

/**
 * The value of a signal frame.
 */
export type SignalValue = { scalar: number } | { vector: Array<number> } | { color: string } | { audio: AudioLevels };

/**
 * What a frame's payload holds. Multi-byte numbers are little-endian; rows run top to bottom
 * without padding unless a stride says otherwise. `size` in the header is in the format's own
 * units (pixels, or cells for `char_grid`).
 */
export type FrameFormat =
  | { type: "indexed8"; colors: number }
  | { type: "bitmap1"; colors: [string, string]; stride: number }
  | { type: "gray8" }
  | { type: "rgba8" }
  | { type: "char_grid"; atlas: string; cell: [number, number] }
  | {
      type: "vector";
      width: number;
      height: number;
      paths: number;
      path_points: number;
      points: number;
      layers: Array<VectorLayer>;
    }
  | { type: "signal"; value: SignalValue };

/**
 * A frame's header (§12.4), on the frame channel with its payload and on control as the
 * `view/frame` event.
 */
export type FrameHeader = {
  view: number;
  /**
   * The job that made it; later generations of a view supersede earlier ones.
   */
  generation: number;
  /**
   * The document revision it shows. Drop frames older than the one on screen.
   */
  rev: number;
  time: Rational;
  /**
   * The node output shown.
   */
  target: PortRef;
  format: FrameFormat;
  size: [number, number];
  /**
   * Composition pixels per frame pixel, on each side: enlarge by this much to show it.
   */
  scale: number;
  /**
   * An intermediate result of a progressive node; a later frame of the same generation follows.
   */
  partial: boolean;
  /**
   * A stateful node could not replay enough frames after a seek.
   */
  approximate: boolean;
  timings: Array<NodeTiming>;
};

/**
 * `view/failed`: a view could not be rendered. `node` is the node to mark, when one is to blame.
 */
export type ViewFailed = {
  view: number;
  generation: number;
  rev: number;
  node: string | null;
  message: string;
  error: EvalError;
};

export type LogLevel = "debug" | "info" | "warn" | "error";

/**
 * `engine/log`: something the engine wants the app's log to hold.
 */
export type LogEvent = { level: LogLevel; message: string };

/** Each method's parameters and result. */
export interface Methods {
  "engine/hello": { params: HelloParams; result: HelloResult };
  "registry/list": { params: NoParams; result: RegistryList };
  "doc/set": { params: DocSetParams; result: DocResult };
  "doc/patch": { params: DocPatchParams; result: DocResult };
  "view/open": { params: ViewOpenParams; result: null };
  "view/close": { params: ViewCloseParams; result: null };
  "asset/put": { params: AssetPutParams; result: AssetPutResult };
  "asset/release": { params: AssetReleaseParams; result: null };
  "cache/stats": { params: NoParams; result: CacheStats };
  "system/capabilities": { params: NoParams; result: SystemCapabilities };
}

/** Each event's parameters. */
export interface Events {
  "view/frame": FrameHeader;
  "view/failed": ViewFailed;
  "engine/log": LogEvent;
}
