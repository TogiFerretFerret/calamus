//! Snapshot generation pin accounting, not a complete MVCC implementation.
//!
//! A commit coordinator must synchronize snapshot acquisition with root
//! publication and reclamation. Pins alone do not provide that guarantee.

use calamus_types::Generation;
use std::{collections::BTreeMap, sync::{Arc, Mutex}};

#[derive(Clone, Default)]
pub struct PinRegistry {
    counts: Arc<Mutex<BTreeMap<Generation, usize>>>,
}

pub struct Pin {
    generation: Generation,
    counts: Arc<Mutex<BTreeMap<Generation, usize>>>,
}

impl PinRegistry {
    pub fn pin(&self, generation: Generation) -> Pin {
        let mut counts = self.counts.lock().expect("pin registry poisoned");
        let count = counts.entry(generation).or_default();
        *count = count.checked_add(1).expect("pin count overflow");
        Pin { generation, counts: Arc::clone(&self.counts) }
    }

    pub fn oldest(&self) -> Option<Generation> {
        self.counts.lock().expect("pin registry poisoned").keys().next().copied()
    }

    pub fn active_generations(&self) -> usize {
        self.counts.lock().expect("pin registry poisoned").len()
    }
}

impl Pin {
    pub fn generation(&self) -> Generation {
        self.generation
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = counts.get_mut(&self.generation) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.generation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_pin_tracks_lifetimes() {
        let registry = PinRegistry::default();
        let a = registry.pin(Generation(4));
        let b = registry.pin(Generation(4));
        let c = registry.pin(Generation(9));
        assert_eq!(registry.active_generations(), 2);
        drop(a);
        assert_eq!(registry.oldest(), Some(Generation(4)));
        drop(b);
        assert_eq!(registry.oldest(), Some(Generation(9)));
        drop(c);
        assert_eq!(registry.oldest(), None);
    }

    #[test]
    fn guard_keeps_registry_alive() {
        let registry = PinRegistry::default();
        let guard = registry.pin(Generation(1));
        drop(registry);
        assert_eq!(guard.generation(), Generation(1));
    }
}
