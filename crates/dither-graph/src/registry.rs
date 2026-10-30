use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::node::{NodeDef, NodeMeta};

/// Every node type the engine knows, by kind and version. Built-in nodes register through explicit
/// functions (no link-time tricks), so the same registry builds on the Web.
#[derive(Default, Clone)]
pub struct Registry {
    nodes: BTreeMap<String, BTreeMap<u32, Arc<dyn NodeDef>>>,
    placeholders: bool,
}

/// One node type as the UI sees it: the latest version's meta and the versions still available.
#[derive(Debug, Clone, Serialize)]
pub struct NodeSchema<'a> {
    #[serde(flatten)]
    pub meta: &'a NodeMeta,
    pub versions: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("{kind} version {version} is registered twice")]
    Duplicate { kind: String, version: u32 },
    #[error("{kind}: {message}")]
    Invalid { kind: String, message: String },
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lets documents hold nodes of unknown types (from missing plugins) as placeholders: their
    /// parameters are kept and their outputs fail.
    pub fn allow_placeholders(&mut self) {
        self.placeholders = true;
    }

    pub fn is_placeholder_ok(&self) -> bool {
        self.placeholders
    }

    /// Adds a node type after checking its meta: a `family.name` kind, unique port and parameter
    /// ids, defaults that pass their own checks.
    pub fn register(&mut self, def: impl NodeDef) -> Result<(), RegistryError> {
        self.register_arc(Arc::new(def))
    }

    pub fn register_arc(&mut self, def: Arc<dyn NodeDef>) -> Result<(), RegistryError> {
        let meta = def.meta();
        let invalid = |message: String| RegistryError::Invalid {
            kind: meta.kind.clone(),
            message,
        };
        if meta.kind.split('.').count() < 2 || meta.kind.split('.').any(str::is_empty) {
            return Err(invalid("kinds are named family.name".into()));
        }
        for ports in [&meta.inputs, &meta.outputs] {
            for (i, p) in ports.iter().enumerate() {
                if ports[..i].iter().any(|q| q.id == p.id) {
                    return Err(invalid(format!("port {:?} twice", p.id)));
                }
            }
        }
        for (i, p) in meta.params.iter().enumerate() {
            if meta.params[..i].iter().any(|q| q.id == p.id) {
                return Err(invalid(format!("parameter {:?} twice", p.id)));
            }
            p.check(&p.default)
                .map_err(|e| invalid(format!("default of {:?}: {e}", p.id)))?;
        }
        let versions = self.nodes.entry(meta.kind.clone()).or_default();
        if versions.contains_key(&meta.version) {
            return Err(RegistryError::Duplicate {
                kind: meta.kind.clone(),
                version: meta.version,
            });
        }
        versions.insert(meta.version, def);
        Ok(())
    }

    pub fn get(&self, kind: &str, version: u32) -> Option<&Arc<dyn NodeDef>> {
        self.nodes.get(kind)?.get(&version)
    }

    pub fn latest(&self, kind: &str) -> Option<&Arc<dyn NodeDef>> {
        self.nodes.get(kind)?.values().next_back()
    }

    pub fn kinds(&self) -> impl Iterator<Item = &str> {
        self.nodes.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The schema of every node type, for the UI to build its menus and panels from.
    pub fn schema(&self) -> Vec<NodeSchema<'_>> {
        self.nodes
            .values()
            .filter_map(|versions| {
                let latest = versions.values().next_back()?;
                Some(NodeSchema {
                    meta: latest.meta(),
                    versions: versions.keys().copied().collect(),
                })
            })
            .collect()
    }
}
