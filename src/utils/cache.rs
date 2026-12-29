//! Fixed-capacity FIFO cache for in-memory UI caches (media handles, OG previews).
//!
//! Keeps memory bounded across long-running desktop sessions without requiring
//! `&mut self` on lookups (so pure `view(&self)` functions can read directly).

use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Default maximum number of cached image handles (avatars, stickers, images).
pub const MEDIA_CACHE_CAPACITY: usize = 512;

/// Default maximum number of cached OpenGraph link preview entries.
pub const OG_CACHE_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
pub struct BoundedCache<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    capacity: usize,
}

impl<K, V> BoundedCache<K, V>
where
    K: Eq + Hash + Clone,
{
    pub fn with_capacity(capacity: usize) -> Self {
        assert!(capacity > 0, "BoundedCache capacity must be > 0");
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            capacity,
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.contains_key(key)
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.get(key)
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        if let Some(existing) = self.map.get_mut(&key) {
            return Some(std::mem::replace(existing, value));
        }

        while self.map.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }

        self.order.push_back(key.clone());
        self.map.insert(key, value)
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_oldest_when_capacity_exceeded() {
        let mut cache = BoundedCache::with_capacity(2);
        assert!(cache.is_empty());

        cache.insert("a".to_string(), 1);
        cache.insert("b".to_string(), 2);
        assert_eq!(cache.len(), 2);

        cache.insert("c".to_string(), 3);
        assert_eq!(cache.len(), 2);
        assert!(!cache.contains_key("a"));
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn updating_existing_key_does_not_evict_or_duplicate() {
        let mut cache = BoundedCache::with_capacity(2);
        cache.insert("a".to_string(), 1);
        cache.insert("b".to_string(), 2);

        let prev = cache.insert("a".to_string(), 10);
        assert_eq!(prev, Some(1));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get("a"), Some(&10));
        assert_eq!(cache.get("b"), Some(&2));

        // Next new insert evicts "a" (oldest) and keeps "b" + "c".
        cache.insert("c".to_string(), 3);
        assert_eq!(cache.len(), 2);
        assert!(!cache.contains_key("a"));
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn clear_empties_map_and_order() {
        let mut cache = BoundedCache::with_capacity(2);
        cache.insert("a".to_string(), 1);
        cache.insert("b".to_string(), 2);
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.len(), 0);
        cache.insert("c".to_string(), 3);
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[hegel::test(test_cases = 100)]
    fn never_exceeds_capacity(tc: hegel::TestCase) {
        use hegel::generators;

        let cap = tc.draw(generators::integers::<usize>().min_value(1).max_value(16));
        let keys = tc.draw(
            generators::vecs(generators::integers::<u8>().min_value(0).max_value(32)).max_size(64),
        );

        let mut cache = BoundedCache::with_capacity(cap);
        for (i, k) in keys.into_iter().enumerate() {
            cache.insert(k, i);
            assert!(cache.len() <= cap);
            assert_eq!(cache.order.len(), cache.map.len());
            assert_eq!(cache.get(&k), Some(&i));
        }
    }
}
