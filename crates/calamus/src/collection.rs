//! Codec-backed collection handles with explicit storage and codec errors.

use crate::{Transaction, TxnError, catalog::CollectionId, codec::Codec, tree::TreeError, txn::Snapshot};
use std::marker::PhantomData;

#[derive(Debug)]
pub enum CollectionError<E> {
    Codec(E),
    Tree(TreeError),
    Transaction(TxnError),
}

pub struct Collection<T, C> {
    id: CollectionId,
    codec: C,
    marker: PhantomData<fn() -> T>,
}

impl<T, C: Codec<T>> Collection<T, C> {
    pub fn new(id: CollectionId, codec: C) -> Self {
        Self { id, codec, marker: PhantomData }
    }

    pub fn get(&self, snapshot: &Snapshot, key: &[u8]) -> Result<Option<T>, CollectionError<C::Error>> {
        snapshot.tree().get(&self.id.key(key)).map_err(CollectionError::Tree)?
            .map(|v| self.codec.decode(&v).map_err(CollectionError::Codec)).transpose()
    }

    pub fn get_in(&self, txn: &Transaction, key: &[u8]) -> Result<Option<T>, CollectionError<C::Error>> {
        txn.get(&self.id.key(key)).map_err(CollectionError::Transaction)?
            .map(|v| self.codec.decode(&v).map_err(CollectionError::Codec)).transpose()
    }

    pub fn put(&self, txn: &mut Transaction, key: &[u8], value: &T) -> Result<(), CollectionError<C::Error>> {
        let bytes = self.codec.encode(value).map_err(CollectionError::Codec)?;
        txn.put(self.id.key(key), bytes).map_err(CollectionError::Transaction)?;
        Ok(())
    }

    pub fn delete(&self, txn: &mut Transaction, key: &[u8]) -> Result<bool, CollectionError<C::Error>> {
        Ok(txn.delete(&self.id.key(key)).map_err(CollectionError::Transaction)?.is_some())
    }
}
