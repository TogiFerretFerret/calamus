//! In-memory collection identity registry. Persistence and transactional
//! schema migration are intentionally not implemented yet.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CollectionId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogError {
    EmptyName,
    Duplicate,
    Exhausted,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    next: u64,
    collections: BTreeMap<String, CollectionId>,
}

impl Catalog {
    pub fn create(&mut self, name: impl Into<String>) -> Result<CollectionId, CatalogError> {
        let name = name.into();
        if name.is_empty() {
            return Err(CatalogError::EmptyName);
        }
        if self.collections.contains_key(&name) {
            return Err(CatalogError::Duplicate);
        }
        let id = CollectionId(self.next);
        self.next = self.next.checked_add(1).ok_or(CatalogError::Exhausted)?;
        self.collections.insert(name, id);
        Ok(id)
    }

    pub fn get(&self, name: &str) -> Option<CollectionId> {
        self.collections.get(name).copied()
    }

    pub fn remove(&mut self, name: &str) -> Option<CollectionId> {
        self.collections.remove(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, CollectionId)> {
        self.collections.iter().map(|(name, id)| (name.as_str(), *id))
    }
}

impl CollectionId {
    /// Fixed-width prefix for namespacing keys in a shared reference tree.
    pub fn key(self, local: &[u8]) -> Vec<u8> {
        let mut key = self.0.to_be_bytes().to_vec();
        key.extend_from_slice(local);
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names_and_no_id_reuse() {
        let mut c = Catalog::default();
        let a = c.create("assignments").unwrap();
        assert_eq!(c.create("assignments"), Err(CatalogError::Duplicate));
        assert_eq!(c.remove("assignments"), Some(a));
        let b = c.create("assignments").unwrap();
        assert_ne!(a.key(b"x"), b.key(b"x"));
        assert_eq!(c.get("assignments"), Some(b));
    }
}

mod persistent;
pub use persistent::{Descriptor, CatalogFailure, PersistentCatalog};
