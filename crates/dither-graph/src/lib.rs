//! L2 of the engine: the document model, parameters and animation, the node registry, evaluation
//! with caching, and the coordinator that decides what to compute.
//!
//! Algorithms (L1) know nothing of nodes; node definitions wrap them (`dither-nodes`). Nothing here
//! touches files, threads or clocks, so it builds for `wasm32-unknown-unknown`.

pub mod cache;
pub mod coord;
pub mod doc;
pub mod eval;
pub mod node;
pub mod overrides;
pub mod param;
mod registry;
mod time;
mod value;

pub use cache::{Cache, CacheStats, Key};
pub use coord::{Coordinator, Effect, Job, Msg, ViewId, ViewSpec};
pub use doc::{Composition, DocOp, NodeInstance, PortRef, Project};
pub use eval::{Env, EvalError, Evaluated, NodeTiming, Request, StateStore, evaluate};
pub use node::{
    Assets, Capabilities, Determinism, EvalCx, EvalFn, Expressions, FnNode, MediaInfo, NoAssets, NodeDef, NodeError,
    NodeMeta, Quality, Spatial, Temporal,
};
pub use param::{ParamSpec, ParamValue, Params};
pub use registry::{NodeSchema, Registry, RegistryError};
pub use time::Rational;
pub use value::{AudioFeatures, PortType, Signal, Value};
