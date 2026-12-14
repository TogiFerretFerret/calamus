//! Codec-backed collection handle for a reference transaction.
//! Catalog identity and uniqueness are caller managed; there is no
//! transactional schema catalog or secondary index enforcement yet.

use crate::{Transaction, catalog::CollectionId, codec::Codec, txn::Snapshot};
use std::marker::PhantomData;

pub struct Collection<T, C> {
    id: CollectionId,
    codec: C,
    marker: PhantomData<fn() -> T>,
}

impl<T, C: Codec<T>> Collection<T, C> {
    pub fn new(id: CollectionId, codec: C) -> Self {
        Self { id, codec, marker: PhantomData }
    }

    pub fn get(&self, snapshot: &Snapshot, key: &[u8]) -> Result<Option<T>, C::Error> {
        snapshot.tree().get(&self.id.key(key)).map(|v| self.codec.decode(v)).transpose()
    }

    pub fn get_in(&self, txn: &Transaction, key: &[u8]) -> Result<Option<T>, C::Error> {
        txn.get(&self.id.key(key)).map(|v| self.codec.decode(v)).transpose()
    }

    pub fn put(&self, txn: &mut Transaction, key: &[u8], value: &T) -> Result<(), C::Error> {
        let bytes = self.codec.encode(value)?;
        txn.put(self.id.key(key), bytes);
        Ok(())
    }

    pub fn delete(&self, txn: &mut Transaction, key: &[u8]) -> bool {
        txn.delete(&self.id.key(key)).is_some()
    }
}
