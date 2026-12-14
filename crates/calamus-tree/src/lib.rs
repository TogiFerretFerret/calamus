//! In-memory ordered reference tree with cheap snapshots.
//! First mutation after cloning copies the entire map. This is not a
//! page-backed B+ tree; it is a correctness oracle for the future tree.

use std::{collections::BTreeMap, sync::Arc};

pub type Key = Vec<u8>;
pub type Value = Vec<u8>;
pub type Row = (Key, Value);

#[derive(Clone, Debug, Default)]
pub struct Tree {
    rows: Arc<BTreeMap<Key, Value>>,
}

impl Tree {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, key: &[u8]) -> Option<&[u8]> {
        self.rows.get(key).map(Vec::as_slice)
    }

    pub fn insert(&mut self, key: Key, value: Value) -> Option<Value> {
        Arc::make_mut(&mut self.rows).insert(key, value)
    }

    pub fn remove(&mut self, key: &[u8]) -> Option<Value> {
        Arc::make_mut(&mut self.rows).remove(key)
    }

    pub fn scan(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.rows.iter().map(|(k, v)| (k.as_slice(), v.as_slice()))
    }

    pub fn prefix<'a>(&'a self, prefix: &'a [u8]) -> impl Iterator<Item = (&'a [u8], &'a [u8])> + 'a {
        self.rows.range(prefix.to_vec()..)
            .take_while(move |(k, _)| k.starts_with(prefix))
            .map(|(k, v)| (k.as_slice(), v.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_and_prefixes() {
        let mut tree = Tree::default();
        tree.insert(b"ab".to_vec(), vec![1]);
        tree.insert(b"ac".to_vec(), vec![2]);
        tree.insert(b"z".to_vec(), vec![3]);
        let old = tree.clone();
        tree.remove(b"ab");
        tree.insert(b"ad".to_vec(), vec![4]);
        assert_eq!(old.get(b"ab"), Some([1].as_slice()));
        assert_eq!(tree.get(b"ab"), None);
        assert_eq!(tree.prefix(b"a").map(|(k, _)| k.to_vec()).collect::<Vec<_>>(), vec![b"ac".to_vec(), b"ad".to_vec()]);
        assert_eq!(tree.prefix(b"").count(), 3);
    }
}
