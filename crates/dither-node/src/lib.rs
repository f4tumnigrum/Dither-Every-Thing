//! L4: the engine as a Node-API module, loaded by the engine host in Electron's utility process.
//!
//! One engine per process, shared by every window's [`Session`] so windows share the result cache
//! and asset contents. A session runs on a thread of its own with jobs on the engine's pool; the
//! Node thread only queues messages and never waits. What the session sends comes back through
//! thread-safe functions: control messages as JSON text, frames as a JSON header and a `Buffer`.
//! Under Electron's V8 memory cage napi-rs copies each payload into V8 memory once (§12.6).

use std::sync::{Arc, LazyLock};

use dither_engine::native::{Session as Native, Sink};
use dither_engine::session::Frame;
use dither_engine::{Engine, Options};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;

/// Bumped when a message or a frame changes shape; the host and the UI check it.
pub const PROTOCOL: u32 = dither_engine::protocol::PROTOCOL;

static ENGINE: LazyLock<Arc<Engine>> = LazyLock::new(|| Engine::new(Options::default()));

#[napi(object)]
pub struct EngineInfo {
    pub version: String,
    pub protocol: u32,
}

#[napi]
pub fn engine_info() -> EngineInfo {
    EngineInfo {
        version: dither_engine::VERSION.into(),
        protocol: PROTOCOL,
    }
}

type EventFn = ThreadsafeFunction<String, (), String, Status, false>;
type FrameFn = ThreadsafeFunction<FnArgs<(String, Buffer)>, (), FnArgs<(String, Buffer)>, Status, false>;

/// Calls into JavaScript without waiting: the calls queue for the Node thread.
struct Callbacks {
    event: EventFn,
    frame: FrameFn,
}

impl Sink for Callbacks {
    fn control(&self, json: String) {
        self.event.call(json, ThreadsafeFunctionCallMode::NonBlocking);
    }

    fn frame(&self, frame: Frame) {
        let header = frame.header_json();
        let args = FnArgs::from((header, Buffer::from(frame.payload)));
        self.frame.call(args, ThreadsafeFunctionCallMode::NonBlocking);
    }
}

/// One window's session. Messages go in with [`Session::send`] and [`Session::put_asset`]; answers,
/// events and frames come out through the callbacks given to the constructor.
#[napi]
pub struct Session {
    inner: Option<Native>,
}

#[napi]
impl Session {
    #[napi(
        constructor,
        ts_args_type = "onEvent: (json: string) => void, onFrame: (header: string, payload: Buffer) => void"
    )]
    pub fn new(on_event: EventFn, on_frame: FrameFn) -> Result<Self> {
        let callbacks = Callbacks {
            event: on_event,
            frame: on_frame,
        };
        let inner = Native::start(&ENGINE, callbacks).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner: Some(inner) })
    }

    /// Queues a control message (JSON text). Answers come back through `onEvent`.
    #[napi]
    pub fn send(&self, json: String) {
        if let Some(inner) = &self.inner {
            inner.send(json);
        }
    }

    /// Queues the bytes of asset `id`, which an `asset/put` names. They are copied; hashing and
    /// decoding happen off this thread.
    #[napi]
    pub fn put_asset(&self, id: String, bytes: &[u8]) {
        if let Some(inner) = &self.inner {
            inner.put_asset(id, bytes.to_vec());
        }
    }

    /// Ends the session: its jobs stop and the callbacks are released, so they no longer keep the
    /// process alive. Later calls do nothing.
    #[napi]
    pub fn close(&mut self) {
        if let Some(inner) = self.inner.take() {
            inner.close();
        }
    }

    #[napi(getter)]
    pub fn closed(&self) -> bool {
        self.inner.is_none()
    }
}
