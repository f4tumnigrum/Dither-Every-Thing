//! The coordinator: a state machine with no I/O that owns the document mirror and the views, and
//! decides what to compute. Hosts drive it — a thread on desktop, the worker loop on the Web, a
//! loop in tests — by feeding it [`Msg`]s and carrying out the [`Effect`]s it returns.

use std::collections::BTreeMap;
use std::sync::Arc;

use dither_base::CancelToken;
use serde::{Deserialize, Serialize};

use crate::doc::{CompId, DocError, DocOp, PortRef, Project};
use crate::eval::{EvalError, Evaluated, Request};
use crate::node::Quality;
use crate::{Rational, Registry};

pub type ViewId = u32;

/// What a view shows. Views are subscriptions: when the document changes, the engine renders every
/// view the change touches, without being asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewSpec {
    pub comp: CompId,
    #[serde(default)]
    pub target: Option<PortRef>,
    #[serde(default)]
    pub time: Rational,
    #[serde(default)]
    pub quality: Quality,
}

#[derive(Debug)]
pub enum Msg {
    /// The whole document, after a (re)connect or a load.
    DocSet {
        rev: u64,
        project: Box<Project>,
    },
    DocPatch {
        rev: u64,
        ops: Vec<DocOp>,
    },
    /// Opens a view or changes what it shows.
    ViewOpen {
        view: ViewId,
        spec: ViewSpec,
    },
    ViewClose {
        view: ViewId,
    },
    /// A job the coordinator started has ended.
    Done {
        view: ViewId,
        generation: u64,
        result: Box<Result<Evaluated, EvalError>>,
    },
}

/// Work for the host.
#[derive(Debug, Clone)]
pub struct Job {
    pub view: ViewId,
    pub generation: u64,
    pub rev: u64,
    pub project: Arc<Project>,
    pub request: Request,
    pub cancel: CancelToken,
}

#[derive(Debug)]
pub enum Effect {
    /// Run [`crate::evaluate`] for the job, then send back [`Msg::Done`].
    Start(Job),
    /// Show this result.
    Frame {
        view: ViewId,
        generation: u64,
        rev: u64,
        evaluated: Box<Evaluated>,
    },
    Failed {
        view: ViewId,
        generation: u64,
        rev: u64,
        error: EvalError,
    },
    /// A document change was applied.
    Applied { rev: u64 },
    /// A document change was refused, and nothing in it applied.
    Rejected {
        rev: u64,
        op: Option<usize>,
        error: DocError,
    },
}

struct View {
    spec: ViewSpec,
    running: Option<(u64, u64, CancelToken)>,
    /// The document changed while a job ran; render again when it ends.
    stale: bool,
    /// The revision of the last frame sent.
    shown: Option<u64>,
}

pub struct Coordinator {
    registry: Arc<Registry>,
    project: Arc<Project>,
    rev: u64,
    views: BTreeMap<ViewId, View>,
    next_gen: u64,
}

impl Coordinator {
    pub fn new(registry: Arc<Registry>) -> Self {
        Self {
            registry,
            project: Arc::new(Project::default()),
            rev: 0,
            views: BTreeMap::new(),
            next_gen: 1,
        }
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    pub fn handle(&mut self, msg: Msg) -> Vec<Effect> {
        let mut effects = Vec::new();
        match msg {
            Msg::DocSet { rev, project } => match project.check(&self.registry) {
                Ok(()) => {
                    self.project = Arc::new(*project);
                    self.rev = rev;
                    effects.push(Effect::Applied { rev });
                    let ids: Vec<ViewId> = self.views.keys().copied().collect();
                    for view in ids {
                        self.refresh(view, true, &mut effects);
                    }
                }
                Err(error) => effects.push(Effect::Rejected { rev, op: None, error }),
            },
            Msg::DocPatch { rev, ops } => {
                if rev <= self.rev {
                    effects.push(Effect::Rejected {
                        rev,
                        op: None,
                        error: DocError::Invalid(format!("revision {rev} is not after {}", self.rev)),
                    });
                    return effects;
                }
                let mut next = (*self.project).clone();
                match next.apply_all(ops, &self.registry) {
                    Ok(touched) => {
                        self.project = Arc::new(next);
                        self.rev = rev;
                        effects.push(Effect::Applied { rev });
                        if !touched.ui_only {
                            let ids: Vec<ViewId> = self
                                .views
                                .iter()
                                .filter(|(_, v)| touched.all || touched.comps.contains(&v.spec.comp))
                                .map(|(id, _)| *id)
                                .collect();
                            for view in ids {
                                // Parameter drags coalesce: the running job finishes and shows,
                                // then the latest document renders. Cancelling every time would
                                // show nothing until the drag stopped.
                                self.refresh(view, false, &mut effects);
                            }
                        }
                    }
                    Err((op, error)) => effects.push(Effect::Rejected {
                        rev,
                        op: Some(op),
                        error,
                    }),
                }
            }
            Msg::ViewOpen { view, spec } => {
                match self.views.get_mut(&view) {
                    Some(v) => v.spec = spec,
                    None => {
                        self.views.insert(
                            view,
                            View {
                                spec,
                                running: None,
                                stale: false,
                                shown: None,
                            },
                        );
                    }
                }
                // A new time or target makes the running job worthless: scrubbing wants the
                // latest frame, not every frame.
                self.refresh(view, true, &mut effects);
            }
            Msg::ViewClose { view } => {
                if let Some(v) = self.views.remove(&view)
                    && let Some((_, _, cancel)) = v.running
                {
                    cancel.cancel();
                }
            }
            Msg::Done {
                view,
                generation,
                result,
            } => {
                let Some(v) = self.views.get_mut(&view) else {
                    return effects;
                };
                let Some((running, rev, _)) = &v.running else {
                    return effects;
                };
                if *running != generation {
                    return effects;
                }
                let rev = *rev;
                v.running = None;
                match *result {
                    Ok(evaluated) => {
                        v.shown = Some(rev);
                        effects.push(Effect::Frame {
                            view,
                            generation,
                            rev,
                            evaluated: Box::new(evaluated),
                        });
                    }
                    Err(EvalError::Cancelled) => {}
                    Err(error) => effects.push(Effect::Failed {
                        view,
                        generation,
                        rev,
                        error,
                    }),
                }
                if v.stale {
                    self.refresh(view, false, &mut effects);
                }
            }
        }
        effects
    }

    /// Renders `view` again: now, cancelling a running job if `cancel`, or else after it.
    fn refresh(&mut self, view: ViewId, cancel: bool, effects: &mut Vec<Effect>) {
        let Some(v) = self.views.get_mut(&view) else {
            return;
        };
        if let Some((_, _, token)) = &v.running {
            if !cancel {
                v.stale = true;
                return;
            }
            token.cancel();
        }
        let generation = self.next_gen;
        self.next_gen += 1;
        let cancel = CancelToken::new();
        v.running = Some((generation, self.rev, cancel.clone()));
        v.stale = false;
        effects.push(Effect::Start(Job {
            view,
            generation,
            rev: self.rev,
            project: self.project.clone(),
            request: Request {
                comp: v.spec.comp.clone(),
                target: v.spec.target.clone(),
                time: v.spec.time,
                quality: v.spec.quality,
            },
            cancel,
        }));
    }
}
