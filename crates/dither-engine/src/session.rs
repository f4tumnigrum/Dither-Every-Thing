//! One window's session as a state machine with no I/O, threads or clock (§5.3, §20 item 2): it
//! takes control messages, asset bytes and finished jobs, and returns messages to send and jobs to
//! run. [`crate::native`] drives it with a thread and a pool; tests drive it a step at a time; the
//! Web worker can drive it from its message loop.
//!
//! The document and views live in a [`Coordinator`]; this adds the protocol around it: parsing
//! requests, matching asset bytes to `asset/put`, encoding results into frames, pinning what views
//! show and forwarding partial results.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use dither_base::CancelToken;
use dither_base::clock::Clock;
use dither_graph::doc::Composition;
use dither_graph::{
    Coordinator, Effect, Env, EvalError, Evaluated, Expressions, Job, Key, Msg, ParamValue, Rational, StateStore,
    Value, ViewId, ViewSpec, evaluate,
};
use serde_json::Value as Json;

use crate::assets::{AssetTable, Blob, Entry};
use crate::engine::{Engine, VERSION};
use crate::frame::{Encoded, encode};
use crate::protocol::{
    self, AssetPutParams, AssetPutResult, BLOB_WAIT_MS, Call, DocResult, ErrorCode, FrameHeader, HelloResult,
    ImageInfo, LogEvent, LogLevel, MAX_BLOB_BYTES, Motion, PROTOCOL, ViewFailed,
};

/// Asset bytes kept while no `asset/put` has claimed them; the oldest go first.
const MAX_UNCLAIMED: usize = 16;
/// The longest asset id.
const MAX_ASSET_ID: usize = 256;

/// What a session reacts to.
pub enum Input {
    /// A control message, as JSON text.
    Control(String),
    /// Bytes from the frame channel, for an `asset/put` of `id` that came or will come.
    Blob { id: String, bytes: Vec<u8> },
    /// A job from [`Output::Run`] ended or sent something.
    Done(Box<Done>),
    /// Time passed: give up on `asset/put`s whose bytes never came.
    Tick,
}

/// What a session asks its host to do.
pub enum Output {
    /// Send this JSON text on control.
    Control(String),
    /// Send this on the frame channel.
    Frame(Frame),
    /// Run this off the session's thread, then hand back what it returns.
    Run(Work),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub header: FrameHeader,
    pub payload: Vec<u8>,
}

impl Frame {
    /// The header as JSON text, as the frame channel carries it.
    pub fn header_json(&self) -> String {
        serde_json::to_string(&self.header).expect("headers serialize")
    }
}

/// A job's result.
pub enum Done {
    Render(Rendered),
    /// An intermediate result of a progressive node, sent while the job still runs.
    Partial(Frame),
    Asset(Stored),
}

pub struct Rendered {
    view: ViewId,
    generation: u64,
    time: Rational,
    result: Result<(Evaluated, Encoded), EvalError>,
}

pub struct Stored {
    request: u32,
    seq: u64,
    params: AssetPutParams,
    result: Result<(Arc<Blob>, Option<ImageInfo>), String>,
}

/// Work too slow for the session's thread.
pub enum Work {
    /// Evaluates a view and encodes the result.
    Render(RenderJob),
    /// Hashes asset bytes and decodes images.
    Asset(AssetJob),
}

pub struct RenderJob {
    engine: Arc<Engine>,
    job: Job,
    assets: Arc<AssetTable>,
    states: Arc<StateStore>,
}

pub struct AssetJob {
    engine: Arc<Engine>,
    request: u32,
    seq: u64,
    params: AssetPutParams,
    bytes: Vec<u8>,
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

impl Work {
    /// Does the work. `partial` hears intermediate results while it runs; panics become errors.
    pub fn run(self, clock: &dyn Clock, partial: &(dyn Fn(Frame) + Sync)) -> Done {
        match self {
            Self::Render(job) => job.run(clock, partial),
            Self::Asset(job) => job.run(),
        }
    }

    /// The job's cancel token, for render jobs.
    pub fn cancel(&self) -> Option<&CancelToken> {
        match self {
            Self::Render(job) => Some(&job.job.cancel),
            Self::Asset(_) => None,
        }
    }
}

impl RenderJob {
    fn run(self, clock: &dyn Clock, partial: &(dyn Fn(Frame) + Sync)) -> Done {
        let Job {
            view,
            generation,
            rev,
            project,
            request,
            cancel,
        } = self.job;
        let target = request.target.clone().or_else(|| {
            let comp = project.compositions.get(&request.comp)?;
            comp.outputs.first().cloned()
        });
        // Only the node the view shows has partial results worth showing.
        let send = |node: &str, value: &Value| {
            let Some(target) = &target else {
                return;
            };
            if node != target.node || cancel.is_cancelled() {
                return;
            }
            let e = encode(value);
            partial(Frame {
                header: FrameHeader {
                    view,
                    generation,
                    rev,
                    time: request.time,
                    target: target.clone(),
                    format: e.format,
                    size: e.size,
                    scale: e.scale,
                    partial: true,
                    approximate: false,
                    timings: Vec::new(),
                },
                payload: e.payload,
            });
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            let assets = self.assets.with_color_management(project.settings.color_management);
            let env = Env {
                registry: &self.engine.registry,
                cache: &self.engine.cache,
                assets: &assets,
                expressions: Some(&self.engine.expressions as &dyn Expressions),
                cancel: &cancel,
                clock,
                states: Some(&self.states),
                partial: Some(&send),
            };
            let evaluated = evaluate(&project, &request, &env)?;
            let encoded = encode(&evaluated.value);
            Ok((evaluated, encoded))
        }))
        .unwrap_or_else(|panic| {
            Err(EvalError::Panic {
                node: target.as_ref().map(|t| t.node.clone()).unwrap_or_default(),
                message: format!("while encoding: {}", panic_message(&*panic)),
            })
        });
        Done::Render(Rendered {
            view,
            generation,
            time: request.time,
            result,
        })
    }
}

impl AssetJob {
    fn run(self) -> Done {
        let Self {
            engine,
            request,
            seq,
            params,
            bytes,
        } = self;
        let result = catch_unwind(AssertUnwindSafe(|| {
            let blob = engine.assets.intern(bytes);
            let image = match params.kind {
                dither_graph::doc::AssetKind::Image | dither_graph::doc::AssetKind::Video => {
                    let decoded = blob.image()?;
                    // An image that moves is decoded whole now, so its first view does not wait.
                    let motion = if dither_io::is_animated(blob.bytes()) {
                        let frames = blob.frames()?;
                        Some(Motion {
                            frames: u32::try_from(frames.len()).unwrap_or(u32::MAX),
                            duration: frames.duration,
                            fps: frames.fps,
                        })
                    } else {
                        None
                    };
                    Some(ImageInfo {
                        width: decoded.image.width(),
                        height: decoded.image.height(),
                        format: decoded.format.into(),
                        alpha: decoded.image.alpha().is_some(),
                        motion,
                    })
                }
                _ => None,
            };
            Ok((blob, image))
        }))
        .unwrap_or_else(|panic| Err(format!("reading the asset crashed: {}", panic_message(&*panic))));
        Done::Asset(Stored {
            request,
            seq,
            params,
            result,
        })
    }
}

struct Waiting {
    request: u32,
    seq: u64,
    params: AssetPutParams,
    deadline: f64,
}

/// A window's session. See the module docs.
pub struct Core {
    engine: Arc<Engine>,
    coord: Coordinator,
    assets: Arc<AssetTable>,
    states: Arc<StateStore>,
    views: BTreeMap<ViewId, ViewSpec>,
    /// The job each view waits for.
    running: HashMap<ViewId, (u64, CancelToken)>,
    /// Encoded results the coordinator is about to show, by view and generation.
    finished: HashMap<(ViewId, u64), (Rational, Encoded)>,
    /// What each view shows, kept in the cache.
    pinned: HashMap<ViewId, Key>,
    unclaimed: VecDeque<(String, Vec<u8>)>,
    waiting: Vec<Waiting>,
    /// The latest `asset/put` or release of each asset id; older stores give way.
    seq: HashMap<String, u64>,
    next_seq: u64,
}

fn log(level: LogLevel, message: impl Into<String>) -> Output {
    Output::Control(protocol::event(
        "engine/log",
        &LogEvent {
            level,
            message: message.into(),
        },
    ))
}

fn answer(id: u32, result: &impl serde::Serialize) -> Output {
    Output::Control(protocol::answer(id, result))
}

fn refuse(id: u32, code: ErrorCode, message: &str) -> Output {
    Output::Control(protocol::refuse(id, code, message))
}

/// Whether `value` names asset `id`, as an asset parameter or a palette asset does.
fn mentions(value: &Json, id: &str) -> bool {
    match value {
        Json::String(s) => s == id,
        Json::Object(o) => o.get("asset").and_then(Json::as_str) == Some(id),
        Json::Array(items) => items.iter().any(|v| mentions(v, id)),
        _ => false,
    }
}

fn uses_asset(comp: &Composition, id: &str) -> bool {
    let in_params = comp.nodes.values().flat_map(|n| n.params.values()).any(|p| match p {
        ParamValue::Const(v) => mentions(v, id),
        ParamValue::Keyed(keys) => keys.iter().any(|k| mentions(&k.value, id)),
        ParamValue::Expr(_) | ParamValue::Link(_) => false,
    });
    in_params || comp.overrides.values().any(|o| o.blob == id)
}

impl Core {
    pub(crate) fn new(engine: Arc<Engine>) -> Self {
        Self {
            coord: Coordinator::new(engine.registry.clone()),
            engine,
            assets: Arc::default(),
            states: Arc::default(),
            views: BTreeMap::new(),
            running: HashMap::new(),
            finished: HashMap::new(),
            pinned: HashMap::new(),
            unclaimed: VecDeque::new(),
            waiting: Vec::new(),
            seq: HashMap::new(),
            next_seq: 1,
        }
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// The document revision the session holds.
    pub fn rev(&self) -> u64 {
        self.coord.rev()
    }

    /// When the session next needs a [`Input::Tick`], in the host's milliseconds.
    pub fn deadline(&self) -> Option<f64> {
        self.waiting.iter().map(|w| w.deadline).min_by(f64::total_cmp)
    }

    /// Reacts to `input`; `now` is the host's clock in milliseconds.
    pub fn handle(&mut self, input: Input, now: f64) -> Vec<Output> {
        let mut out = Vec::new();
        match input {
            Input::Control(text) => match protocol::parse(&text) {
                Ok((id, call)) => self.call(id, call, now, &mut out),
                Err(refusal) => match refusal.id {
                    Some(id) => out.push(refuse(id, refusal.code, &refusal.message)),
                    None => out.push(log(LogLevel::Warn, format!("dropped a message: {}", refusal.message))),
                },
            },
            Input::Blob { id, bytes } => self.blob(id, bytes, &mut out),
            Input::Done(done) => match *done {
                Done::Render(rendered) => self.rendered(rendered, &mut out),
                Done::Partial(frame) => self.partial(frame, &mut out),
                Done::Asset(stored) => self.stored(stored, &mut out),
            },
            Input::Tick => {
                let (expired, waiting) = std::mem::take(&mut self.waiting)
                    .into_iter()
                    .partition(|w| w.deadline <= now);
                self.waiting = waiting;
                for w in expired {
                    let message = format!(
                        "the bytes of asset {:?} did not arrive on the frame channel within {} s",
                        w.params.id,
                        BLOB_WAIT_MS / 1000
                    );
                    out.push(refuse(w.request, ErrorCode::BadParams, &message));
                }
            }
        }
        out
    }

    /// Ends the session: cancels its jobs and lets go of what its views showed.
    pub fn close(&mut self) {
        for (_, cancel) in self.running.values() {
            cancel.cancel();
        }
        self.running.clear();
        for (_, key) in self.pinned.drain() {
            self.engine.cache.unpin(key);
        }
    }

    fn call(&mut self, id: u32, call: Call, now: f64, out: &mut Vec<Output>) {
        match call {
            Call::Hello(p) => {
                if p.protocol == PROTOCOL {
                    out.push(answer(
                        id,
                        &HelloResult {
                            protocol: PROTOCOL,
                            version: VERSION.into(),
                        },
                    ));
                } else {
                    let message = format!("this engine speaks protocol {PROTOCOL}, not {}", p.protocol);
                    out.push(refuse(id, ErrorCode::BadParams, &message));
                }
            }
            Call::RegistryList => out.push(Output::Control(format!(
                r#"{{"id":{id},"result":{}}}"#,
                self.engine.registry_json()
            ))),
            Call::DocSet(p) => {
                let effects = self.coord.handle(Msg::DocSet {
                    rev: p.rev,
                    project: p.project,
                });
                // A new document starts its stateful nodes afresh.
                if effects.iter().any(|e| matches!(e, Effect::Applied { .. })) {
                    self.states.clear();
                }
                self.effects(effects, Some(id), out);
            }
            Call::DocPatch(p) => {
                let effects = self.coord.handle(Msg::DocPatch { rev: p.rev, ops: p.ops });
                self.effects(effects, Some(id), out);
            }
            Call::ViewOpen(p) => {
                self.views.insert(p.view, p.spec.clone());
                let effects = self.coord.handle(Msg::ViewOpen {
                    view: p.view,
                    spec: p.spec,
                });
                out.push(answer(id, &()));
                self.effects(effects, None, out);
            }
            Call::ViewClose(p) => {
                self.views.remove(&p.view);
                self.running.remove(&p.view);
                if let Some(key) = self.pinned.remove(&p.view) {
                    self.engine.cache.unpin(key);
                }
                let effects = self.coord.handle(Msg::ViewClose { view: p.view });
                out.push(answer(id, &()));
                self.effects(effects, None, out);
            }
            Call::AssetPut(p) => {
                if p.id.is_empty() || p.id.len() > MAX_ASSET_ID {
                    out.push(refuse(id, ErrorCode::BadParams, "asset ids are 1 to 256 bytes"));
                    return;
                }
                // Version the request when it arrives, not when its bytes happen to arrive on
                // the other channel: a later release or put must supersede it.
                let seq = self.next_seq;
                self.next_seq += 1;
                self.seq.insert(p.id.clone(), seq);
                match self.unclaimed.iter().position(|(a, _)| *a == p.id) {
                    Some(i) => {
                        let (_, bytes) = self.unclaimed.remove(i).expect("found");
                        self.store(id, seq, p, bytes, out);
                    }
                    None => self.waiting.push(Waiting {
                        request: id,
                        seq,
                        params: p,
                        deadline: now + f64::from(BLOB_WAIT_MS),
                    }),
                }
            }
            Call::AssetRelease(p) => {
                Arc::make_mut(&mut self.assets).remove(&p.id);
                self.unclaimed.retain(|(a, _)| *a != p.id);
                self.waiting.retain(|w| {
                    if w.params.id != p.id {
                        return true;
                    }
                    out.push(refuse(
                        w.request,
                        ErrorCode::Failed,
                        "asset released before its bytes arrived",
                    ));
                    false
                });
                self.seq.insert(p.id, self.next_seq);
                self.next_seq += 1;
                out.push(answer(id, &()));
            }
            Call::CacheStats => out.push(answer(id, &self.engine.cache_stats())),
            Call::Capabilities => out.push(answer(id, &self.engine.capabilities())),
        }
    }

    fn effects(&mut self, effects: Vec<Effect>, request: Option<u32>, out: &mut Vec<Output>) {
        for effect in effects {
            match effect {
                Effect::Applied { rev } => {
                    if let Some(id) = request {
                        out.push(answer(id, &DocResult::Applied { rev }));
                    }
                }
                Effect::Rejected { rev, op, error } => {
                    if let Some(id) = request {
                        let result = DocResult::Rejected {
                            rev,
                            op: op.map(|i| i as u32),
                            message: error.to_string(),
                        };
                        out.push(answer(id, &result));
                    }
                }
                Effect::Start(job) => {
                    self.running.insert(job.view, (job.generation, job.cancel.clone()));
                    out.push(Output::Run(Work::Render(RenderJob {
                        engine: self.engine.clone(),
                        job,
                        assets: self.assets.clone(),
                        states: self.states.clone(),
                    })));
                }
                Effect::Frame {
                    view,
                    generation,
                    rev,
                    evaluated,
                } => {
                    let Some((time, encoded)) = self.finished.remove(&(view, generation)) else {
                        continue;
                    };
                    self.engine.cache.pin(evaluated.key);
                    if let Some(old) = self.pinned.insert(view, evaluated.key) {
                        self.engine.cache.unpin(old);
                    }
                    let header = FrameHeader {
                        view,
                        generation,
                        rev,
                        time,
                        target: evaluated.target,
                        format: encoded.format,
                        size: encoded.size,
                        scale: encoded.scale,
                        partial: false,
                        approximate: evaluated.approximate,
                        timings: evaluated.timings,
                    };
                    out.push(Output::Control(protocol::event("view/frame", &header)));
                    out.push(Output::Frame(Frame {
                        header,
                        payload: encoded.payload,
                    }));
                }
                Effect::Failed {
                    view,
                    generation,
                    rev,
                    error,
                } => {
                    let failed = ViewFailed {
                        view,
                        generation,
                        rev,
                        node: error.node().map(str::to_owned),
                        message: error.to_string(),
                        error,
                    };
                    out.push(Output::Control(protocol::event("view/failed", &failed)));
                }
            }
        }
    }

    /// Forwards an intermediate result, if its job is still the one its view waits for.
    fn partial(&mut self, frame: Frame, out: &mut Vec<Output>) {
        let header = &frame.header;
        let current = self
            .running
            .get(&header.view)
            .is_some_and(|(g, cancel)| *g == header.generation && !cancel.is_cancelled());
        if current {
            out.push(Output::Control(protocol::event("view/frame", header)));
            out.push(Output::Frame(frame));
        }
    }

    fn rendered(&mut self, rendered: Rendered, out: &mut Vec<Output>) {
        let Rendered {
            view,
            generation,
            time,
            result,
        } = rendered;
        if self.running.get(&view).is_some_and(|(g, _)| *g == generation) {
            self.running.remove(&view);
        }
        let result = result.map(|(evaluated, encoded)| {
            self.finished.insert((view, generation), (time, encoded));
            evaluated
        });
        let effects = self.coord.handle(Msg::Done {
            view,
            generation,
            result: Box::new(result),
        });
        self.effects(effects, None, out);
        self.finished.remove(&(view, generation));
    }

    fn blob(&mut self, id: String, bytes: Vec<u8>, out: &mut Vec<Output>) {
        if bytes.len() > MAX_BLOB_BYTES || id.is_empty() || id.len() > MAX_ASSET_ID {
            out.push(log(
                LogLevel::Warn,
                format!("dropped the bytes of asset {id:?}: over the size limits"),
            ));
            return;
        }
        if let Some(i) = self.waiting.iter().position(|w| w.params.id == id) {
            let w = self.waiting.remove(i);
            self.store(w.request, w.seq, w.params, bytes, out);
            return;
        }
        self.unclaimed.retain(|(a, _)| *a != id);
        self.unclaimed.push_back((id, bytes));
        while self.unclaimed.len() > MAX_UNCLAIMED {
            if let Some((dropped, _)) = self.unclaimed.pop_front() {
                out.push(log(
                    LogLevel::Warn,
                    format!("dropped the bytes of asset {dropped:?}: no asset/put claimed them"),
                ));
            }
        }
    }

    fn store(&mut self, request: u32, seq: u64, params: AssetPutParams, bytes: Vec<u8>, out: &mut Vec<Output>) {
        if self.seq.get(&params.id) != Some(&seq) {
            out.push(refuse(
                request,
                ErrorCode::Failed,
                "asset put superseded before its bytes arrived",
            ));
            return;
        }
        out.push(Output::Run(Work::Asset(AssetJob {
            engine: self.engine.clone(),
            request,
            seq,
            params,
            bytes,
        })));
    }

    fn stored(&mut self, stored: Stored, out: &mut Vec<Output>) {
        let Stored {
            request,
            seq,
            params,
            result,
        } = stored;
        if self.seq.get(&params.id) != Some(&seq) {
            let message = format!("a later asset/put or asset/release of {:?} came first", params.id);
            out.push(refuse(request, ErrorCode::Failed, &message));
            return;
        }
        let (blob, image) = match result {
            Ok(stored) => stored,
            Err(message) => {
                out.push(refuse(request, ErrorCode::Failed, &message));
                return;
            }
        };
        let result = AssetPutResult {
            id: params.id.clone(),
            hash: blob.hex(),
            bytes: blob.bytes().len() as u64,
            image,
        };
        Arc::make_mut(&mut self.assets).insert(
            params.id.clone(),
            Entry {
                blob,
                kind: params.kind,
                name: params.name,
            },
        );
        out.push(answer(request, &result));
        // Views that use the asset render again with it.
        let project = self.coord.project().clone();
        let affected: Vec<(ViewId, ViewSpec)> = self
            .views
            .iter()
            .filter(|(_, spec)| {
                project
                    .compositions
                    .get(&spec.comp)
                    .is_some_and(|c| uses_asset(c, &params.id))
            })
            .map(|(v, s)| (*v, s.clone()))
            .collect();
        for (view, spec) in affected {
            let effects = self.coord.handle(Msg::ViewOpen { view, spec });
            self.effects(effects, None, out);
        }
    }
}
