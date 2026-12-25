//! Files held to a number of bytes, the least recently used going first.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    time::SystemTime,
};

/// The size of each file held, by its key, and when it was last used. The
/// files themselves are the caller's to write and remove.
pub struct Capped<K> {
    /// How many bytes the files are held to.
    cap: u64,
    held: HashMap<K, (u64, SystemTime)>,
    total: u64,
}

impl<K: Clone + Eq + Hash> Capped<K> {
    pub fn new(cap: u64) -> Self {
        Self {
            cap,
            held: HashMap::new(),
            total: 0,
        }
    }

    pub fn has(&self, key: &K) -> bool {
        self.held.contains_key(key)
    }

    /// Hold the file of `key`, in place of the one held.
    pub fn insert(&mut self, key: K, size: u64, used: SystemTime) {
        self.remove(&key);
        self.held.insert(key, (size, used));
        self.total += size;
    }

    pub fn remove(&mut self, key: &K) {
        if let Some((size, _)) = self.held.remove(key) {
            self.total -= size;
        }
    }

    /// Count the file of `key` as used now.
    pub fn touch(&mut self, key: &K) {
        if let Some((_, used)) = self.held.get_mut(key) {
            *used = SystemTime::now();
        }
    }

    /// Let go of the least recently used files not in `pinned` until the rest
    /// fit the cap, and answer which.
    pub fn trim(&mut self, pinned: &HashSet<K>) -> Vec<K> {
        let mut gone = Vec::new();
        while self.total > self.cap {
            let Some(oldest) = self
                .held
                .iter()
                .filter(|(key, _)| !pinned.contains(*key))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove(&oldest);
            gone.push(oldest);
        }
        gone
    }

    /// Let go of every file whose key `keep` refuses.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let total = &mut self.total;
        self.held.retain(|key, (size, _)| {
            let kept = keep(key);
            if !kept {
                *total -= *size;
            }
            kept
        });
    }
}
