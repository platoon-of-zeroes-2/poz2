//! A cache with a cap in bytes. What was not used for the longest time goes first.

use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::Arc;

/// Holds values up to a total of [`ByteCache::cap`] bytes. A value that was handed out lives on
/// for as long as its user keeps the [`Arc`], also when the cache has let go of it.
#[derive(Debug)]
pub struct ByteCache<K, V> {
    cap: usize,
    held: usize,
    clock: u64,
    slots: HashMap<K, Slot<V>>,
    /// Keys by when they were last used.
    by_use: BTreeMap<u64, K>,
}

#[derive(Debug)]
struct Slot<V> {
    value: Arc<V>,
    bytes: usize,
    used: u64,
}

impl<K: Clone + Eq + Hash, V> ByteCache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self { cap, held: 0, clock: 0, slots: HashMap::new(), by_use: BTreeMap::new() }
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Bytes held now. Never more than the cap.
    pub fn held(&self) -> usize {
        self.held
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn get<Q>(&mut self, key: &Q) -> Option<Arc<V>>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let slot = self.slots.get_mut(key)?;
        self.clock += 1;
        if let Some(key) = self.by_use.remove(&std::mem::replace(&mut slot.used, self.clock)) {
            self.by_use.insert(self.clock, key);
        }
        Some(slot.value.clone())
    }

    /// Holds `value`, which takes `bytes`, in place of what `key` had. One that is larger than
    /// the whole cap is not held at all.
    pub fn insert(&mut self, key: K, value: Arc<V>, bytes: usize) {
        self.remove(&key);
        if bytes > self.cap {
            return;
        }
        while self.held + bytes > self.cap {
            let Some((_, oldest)) = self.by_use.pop_first() else { break };
            if let Some(slot) = self.slots.remove(&oldest) {
                self.held -= slot.bytes;
            }
        }
        self.clock += 1;
        self.held += bytes;
        self.by_use.insert(self.clock, key.clone());
        self.slots.insert(key, Slot { value, bytes, used: self.clock });
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<Arc<V>>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let slot = self.slots.remove(key)?;
        self.by_use.remove(&slot.used);
        self.held -= slot.bytes;
        Some(slot.value)
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.by_use.clear();
        self.held = 0;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Weak;

    use super::*;

    fn cache_of(cap: usize, keys: &[(&'static str, usize)]) -> ByteCache<&'static str, Vec<u8>> {
        let mut cache = ByteCache::new(cap);
        for (key, bytes) in keys {
            cache.insert(*key, Arc::new(vec![0; *bytes]), *bytes);
        }
        cache
    }

    #[test]
    fn what_was_not_used_for_longest_goes_first() {
        let mut cache = cache_of(30, &[("a", 10), ("b", 10), ("c", 10)]);
        assert!(cache.get("a").is_some());
        cache.insert("d", Arc::new(vec![0; 10]), 10);
        assert!(cache.get("b").is_none(), "b was the oldest");
        assert!(["a", "c", "d"].iter().all(|k| cache.get(k).is_some()));
        assert_eq!((cache.held(), cache.len()), (30, 3));
    }

    #[test]
    fn a_large_one_pushes_out_as_many_as_it_needs() {
        let mut cache = cache_of(30, &[("a", 10), ("b", 10), ("c", 10)]);
        cache.insert("d", Arc::new(vec![0; 15]), 15);
        assert_eq!((cache.held(), cache.len()), (25, 2));
        assert!(cache.get("c").is_some() && cache.get("d").is_some());
    }

    #[test]
    fn one_that_never_fits_is_not_held_and_pushes_nothing_out() {
        let mut cache = cache_of(30, &[("a", 10), ("b", 10)]);
        cache.insert("huge", Arc::new(vec![0; 31]), 31);
        assert_eq!((cache.held(), cache.len()), (20, 2));
        assert!(cache.get("huge").is_none());
    }

    #[test]
    fn the_same_key_again_counts_once() {
        let mut cache = cache_of(30, &[("a", 10), ("a", 20)]);
        assert_eq!((cache.held(), cache.len()), (20, 1));
        assert_eq!(cache.get("a").map(|v| v.len()), Some(20));
        assert!(cache.remove("a").is_some());
        assert_eq!((cache.held(), cache.is_empty()), (0, true));
    }

    /// Ten thousand values through a small cache: it stays under its cap, and what it let go of
    /// is really freed.
    #[test]
    fn under_load_it_keeps_to_the_cap_and_leaks_nothing() {
        const CAP: usize = 64 << 10;
        let mut cache = ByteCache::new(CAP);
        let mut seen: Vec<Weak<Vec<u8>>> = Vec::new();
        for i in 0..10_000usize {
            let bytes = 1 + (i * 7919) % 4096;
            let value = Arc::new(vec![0u8; bytes]);
            seen.push(Arc::downgrade(&value));
            cache.insert(i % 500, value, bytes);
            cache.get(&((i * 31) % 500));
            assert!(cache.held() <= CAP);
        }
        let alive: Vec<Arc<Vec<u8>>> = seen.iter().filter_map(Weak::upgrade).collect();
        assert_eq!(alive.len(), cache.len());
        assert_eq!(alive.iter().map(|v| v.len()).sum::<usize>(), cache.held());
        assert_eq!(cache.by_use.len(), cache.len());
        drop(alive);
        cache.clear();
        assert!(seen.iter().all(|v| v.upgrade().is_none()));
        assert_eq!(cache.held(), 0);
    }
}
