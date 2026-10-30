//! The desktop driver (§5.3): a coordinator thread per session that owns its [`Core`], fed through a
//! channel; jobs run on the engine's rayon pool and come back through the same channel. Nothing here
//! blocks the caller, which is the Node thread in the napi module.

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use dither_base::clock::Clock;

use crate::engine::Engine;
use crate::session::{Done, Frame, Input, Output};

/// Where a session's messages go: the control channel and the frame channel.
pub trait Sink: Send + 'static {
    fn control(&self, json: String);
    fn frame(&self, frame: Frame);
}

enum Message {
    Input(Input),
    Close,
}

/// Milliseconds since the session started.
#[derive(Clone, Copy)]
struct Monotonic(Instant);

impl Clock for Monotonic {
    fn now_ms(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// A window's session on its own thread. Dropping it ends the session.
pub struct Session {
    tx: Sender<Message>,
}

impl Session {
    pub fn start(engine: &Arc<Engine>, sink: impl Sink) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let core = engine.session();
        let engine = engine.clone();
        let jobs = tx.clone();
        std::thread::Builder::new()
            .name("dither-session".into())
            .spawn(move || {
                let clock = Monotonic(Instant::now());
                let mut core = core;
                loop {
                    let message = match core.deadline() {
                        Some(at) => {
                            let wait = Duration::from_secs_f64((at - clock.now_ms()).max(0.0) / 1000.0);
                            match rx.recv_timeout(wait) {
                                Ok(m) => m,
                                Err(RecvTimeoutError::Timeout) => Message::Input(Input::Tick),
                                Err(RecvTimeoutError::Disconnected) => Message::Close,
                            }
                        }
                        None => rx.recv().unwrap_or(Message::Close),
                    };
                    let Message::Input(input) = message else {
                        break;
                    };
                    let mut outputs = core.handle(input, clock.now_ms());
                    if core.deadline().is_some_and(|at| at <= clock.now_ms()) {
                        outputs.extend(core.handle(Input::Tick, clock.now_ms()));
                    }
                    for output in outputs {
                        match output {
                            Output::Control(json) => sink.control(json),
                            Output::Frame(frame) => sink.frame(frame),
                            Output::Run(work) => {
                                let back = jobs.clone();
                                engine.pool.spawn(move || {
                                    let partial = |frame: Frame| {
                                        let partial = Box::new(Done::Partial(frame));
                                        let _ = back.send(Message::Input(Input::Done(partial)));
                                    };
                                    let done = work.run(&clock, &partial);
                                    let _ = back.send(Message::Input(Input::Done(Box::new(done))));
                                });
                            }
                        }
                    }
                }
                core.close();
            })?;
        Ok(Self { tx })
    }

    /// A control message, as JSON text.
    pub fn send(&self, json: String) {
        let _ = self.tx.send(Message::Input(Input::Control(json)));
    }

    /// Bytes from the frame channel for asset `id`.
    pub fn put_asset(&self, id: String, bytes: Vec<u8>) {
        let _ = self.tx.send(Message::Input(Input::Blob { id, bytes }));
    }

    /// Ends the session: its jobs are cancelled and nothing more reaches the sink.
    pub fn close(&self) {
        let _ = self.tx.send(Message::Close);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
