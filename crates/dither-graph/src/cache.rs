use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use xxhash_rust::xxh3::Xxh3;

use crate::Value;

/// A content-addressed cache key: 128 bits of XXH3 over everything that decides a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub u128);

/// Builds a [`Key`]. Each part is length-prefixed, so different splits never collide.
pub struct KeyBuilder(Xxh3);

impl KeyBuilder {
    pub fn new(domain: &str) -> Self {
        let mut b = Self(Xxh3::new());
        b.str(domain);
        b
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }

    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }

    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    pub fn key(&mut self, k: Key) -> &mut Self {
        self.bytes(&k.0.to_le_bytes())
    }

    pub fn finish(&self) -> Key {
        Key(self.0.digest128())
    }
}

/// The outputs of one node evaluation.
pub type Outputs = Arc<[Value]>;

struct Entry {
    outputs: Outputs,
    bytes: usize,
    /// GreedyDual-Size priority: the clock at the last use plus cost per byte.
    priority: f64,
    cost: f64,
    pins: u32,
    /// When it was last used, to break priority ties the same way every time.
    used_at: u64,
}

struct Inner {
    entries: HashMap<Key, Entry>,
    used: usize,
    /// Rises to the priority of each evicted entry, so entries not used for a while age out.
    clock: f64,
    /// Counts uses, for [`Entry::used_at`].
    tick: u64,
    hits: u64,
    misses: u64,
}

/// The in-memory result cache, shared by every view, window and project.
///
/// Eviction is cost-aware (GreedyDual-Size): results that took long to compute and are small stay
/// longest. Pinned results (what views show) never leave.
pub struct Cache {
    inner: Mutex<Inner>,
    budget: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: usize,
    pub budget: usize,
    pub hits: u64,
    pub misses: u64,
}

impl Cache {
    pub fn new(budget: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                entries: HashMap::new(),
                used: 0,
                clock: 0.0,
                tick: 0,
                hits: 0,
                misses: 0,
            }),
            budget,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self, key: Key) -> Option<Outputs> {
        let mut inner = self.lock();
        let clock = inner.clock;
        inner.tick += 1;
        let tick = inner.tick;
        match inner.entries.get_mut(&key) {
            Some(e) => {
                e.priority = clock + e.cost / e.bytes.max(1) as f64;
                e.used_at = tick;
                let outputs = e.outputs.clone();
                inner.hits += 1;
                Some(outputs)
            }
            None => {
                inner.misses += 1;
                None
            }
        }
    }

    /// Stores outputs that took `cost_ms` to compute, then evicts down to the budget.
    pub fn put(&self, key: Key, outputs: Outputs, cost_ms: f64) {
        let bytes: usize = outputs.iter().map(Value::bytes).sum::<usize>() + 64;
        if bytes > self.budget {
            return;
        }
        let mut inner = self.lock();
        let cost = cost_ms.max(0.01);
        let priority = inner.clock + cost / bytes as f64;
        let pins = inner.entries.get(&key).map_or(0, |e| e.pins);
        inner.tick += 1;
        let used_at = inner.tick;
        if let Some(old) = inner.entries.insert(
            key,
            Entry {
                outputs,
                bytes,
                priority,
                cost,
                pins,
                used_at,
            },
        ) {
            inner.used -= old.bytes;
        }
        inner.used += bytes;
        self.evict(&mut inner);
    }

    /// Drops the lowest-priority unpinned entries until under budget; of equal priorities, the one
    /// used longest ago goes first, so eviction never depends on hash order.
    fn evict(&self, inner: &mut Inner) {
        while inner.used > self.budget {
            let Some((&key, priority)) = inner
                .entries
                .iter()
                .filter(|(_, e)| e.pins == 0)
                .min_by(|a, b| {
                    a.1.priority
                        .total_cmp(&b.1.priority)
                        .then(a.1.used_at.cmp(&b.1.used_at))
                })
                .map(|(k, e)| (k, e.priority))
            else {
                break;
            };
            let e = inner.entries.remove(&key).expect("entry just found");
            inner.used -= e.bytes;
            inner.clock = priority;
        }
    }

    /// Keeps `key` until as many [`Cache::unpin`]s.
    pub fn pin(&self, key: Key) {
        if let Some(e) = self.lock().entries.get_mut(&key) {
            e.pins += 1;
        }
    }

    pub fn unpin(&self, key: Key) {
        let mut inner = self.lock();
        if let Some(e) = inner.entries.get_mut(&key) {
            e.pins = e.pins.saturating_sub(1);
        }
        self.evict(&mut inner);
    }

    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.entries.retain(|_, e| e.pins > 0);
        inner.used = inner.entries.values().map(|e| e.bytes).sum();
    }

    pub fn stats(&self) -> CacheStats {
        let inner = self.lock();
        CacheStats {
            entries: inner.entries.len(),
            bytes: inner.used,
            budget: self.budget,
            hits: inner.hits,
            misses: inner.misses,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Signal;

    fn value() -> Outputs {
        Arc::from(vec![Value::Signal(Signal::Scalar(1.0))])
    }

    #[test]
    fn keys_separate_parts() {
        let a = KeyBuilder::new("n").str("ab").str("c").finish();
        let b = KeyBuilder::new("n").str("a").str("bc").finish();
        assert_ne!(a, b);
    }

    #[test]
    fn expensive_results_outlive_cheap_ones() {
        // Each entry is 96 bytes; room for two.
        let cache = Cache::new(200);
        cache.put(Key(1), value(), 100.0);
        cache.put(Key(2), value(), 1.0);
        cache.put(Key(3), value(), 1.0);
        assert!(cache.get(Key(1)).is_some());
        assert!(cache.get(Key(2)).is_none());
        assert!(cache.get(Key(3)).is_some());
    }

    #[test]
    fn pinned_results_stay() {
        let cache = Cache::new(200);
        cache.put(Key(1), value(), 0.1);
        cache.pin(Key(1));
        cache.put(Key(2), value(), 100.0);
        cache.put(Key(3), value(), 100.0);
        assert!(cache.get(Key(1)).is_some());
        cache.unpin(Key(1));
        cache.put(Key(4), value(), 100.0);
        cache.put(Key(5), value(), 100.0);
        assert!(cache.get(Key(1)).is_none());
    }
}
