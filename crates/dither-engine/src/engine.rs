//! What every window shares: node types, the result cache, asset contents, expressions and, on
//! desktop, the thread pool jobs run on.

use std::sync::{Arc, OnceLock};

use dither_color::BUILTINS;
use dither_graph::{Cache, Registry};

use crate::assets::AssetStore;
use crate::expr::Rhai;
use crate::protocol::{self, CacheStats, FrameFormat, PaletteInfo, RegistryList, SystemCapabilities};
use crate::session::Core;

/// The engine's version, as `engine/hello` reports it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Image files `asset/put` decodes (`dither_io::decode`).
const IMAGE_FORMATS: &[&str] = &["png", "jpeg", "gif", "webp", "tiff", "bmp", "ico", "qoi", "tga", "pnm"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The result cache's budget.
    pub cache_bytes: usize,
    /// Threads for jobs; by default one fewer than the machine has, leaving one for the UI.
    pub threads: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cache_bytes: 1 << 30,
            threads: None,
        }
    }
}

pub struct Engine {
    pub(crate) registry: Arc<Registry>,
    pub(crate) cache: Cache,
    pub(crate) assets: AssetStore,
    pub(crate) expressions: Rhai,
    registry_json: OnceLock<String>,
    threads: usize,
    #[cfg(feature = "native")]
    pub(crate) pool: rayon::ThreadPool,
}

impl Engine {
    /// An engine with every built-in node.
    pub fn new(options: Options) -> Arc<Self> {
        Self::with_registry(dither_nodes::builtins(), options)
    }

    pub fn with_registry(registry: Registry, options: Options) -> Arc<Self> {
        let available = std::thread::available_parallelism().map_or(1, usize::from);
        let threads = options.threads.unwrap_or(available.saturating_sub(1)).max(1);
        Arc::new(Self {
            registry: Arc::new(registry),
            cache: Cache::new(options.cache_bytes),
            assets: AssetStore::default(),
            expressions: Rhai::new(),
            registry_json: OnceLock::new(),
            threads,
            #[cfg(feature = "native")]
            pool: rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .thread_name(|i| format!("dither-job-{i}"))
                // Jobs catch their own panics; this is for anything that slips past.
                .panic_handler(|_| {})
                .build()
                .expect("a thread pool"),
        })
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    pub fn assets(&self) -> &AssetStore {
        &self.assets
    }

    /// A new window's session, to drive by hand (tests, the Web worker) or through
    /// [`crate::native::Session`].
    pub fn session(self: &Arc<Self>) -> Core {
        Core::new(self.clone())
    }

    /// The `registry/list` result as JSON, made once.
    pub(crate) fn registry_json(&self) -> &str {
        self.registry_json.get_or_init(|| {
            let list = RegistryList {
                nodes: self.registry.schema(),
                palettes: BUILTINS
                    .iter()
                    .map(|b| PaletteInfo {
                        name: b.name.into(),
                        description: b.description.into(),
                        colors: b.palette().colors().iter().map(ToString::to_string).collect(),
                    })
                    .collect(),
            };
            serde_json::to_string(&list).expect("the registry serializes")
        })
    }

    pub(crate) fn cache_stats(&self) -> CacheStats {
        let s = self.cache.stats();
        CacheStats {
            entries: s.entries as u64,
            bytes: s.bytes as u64,
            budget: s.budget as u64,
            hits: s.hits,
            misses: s.misses,
            assets: self.assets.len() as u64,
        }
    }

    pub(crate) fn capabilities(&self) -> SystemCapabilities {
        SystemCapabilities {
            protocol: protocol::PROTOCOL,
            version: VERSION.into(),
            threads: self.threads as u32,
            gpu: false,
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            frame_formats: FrameFormat::NAMES.iter().map(|s| (*s).into()).collect(),
            image_formats: IMAGE_FORMATS.iter().map(|s| (*s).into()).collect(),
            expressions: "rhai".into(),
            max_message_bytes: protocol::MAX_MESSAGE_BYTES as u64,
            max_blob_bytes: protocol::MAX_BLOB_BYTES as u64,
        }
    }
}
