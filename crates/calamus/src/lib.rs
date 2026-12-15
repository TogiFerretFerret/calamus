//! Experimental Calamus page-backed database and storage primitives.
//! Default devices are volatile; file databases use alternating durable superblocks.

extern crate self as calamus;

mod collection;
mod managed;
mod typed_query;
mod typed_subscription;
pub use typed_subscription::{TypedSubscription, TypedEvent};
pub use typed_query::{ProjectedRow,row_bytes};
mod cross_query;
pub use cross_query::{JoinQuery,JoinError,JoinStrategy,join_collections};
pub use managed::{ManagedCollection, ManagedError, MigrationError, RecordRows};
pub use collection::{Collection, CollectionError};

pub use calamus_alloc as alloc;
pub use calamus_format as format;
pub use calamus_graph as graph;
pub use calamus_mvcc as mvcc;
pub use calamus_pager as pager;
pub use calamus_io as io;
pub use calamus_key as key;
pub use calamus_types::{Generation, PageId};
pub use calamus_catalog as catalog;
pub use calamus_codec as codec;
pub use calamus_derive::CalamusRecord;
pub use calamus_exec as exec;
pub use calamus_expr as expr;
pub use calamus_plan as plan;
pub use calamus_proto as proto;
pub use calamus_reactive as reactive;
pub use calamus_schema as schema;
pub use calamus_tree as tree;
pub use calamus_txn as txn;
pub use txn::{Database, Transaction, TxnError};

#[cfg(test)]
mod tests {
    use super::*;
    use io::PageDevice;

    #[test]
    fn page_device_roundtrip() {
        let device = io::MemoryDevice::new(format::DEFAULT_PAGE_SIZE).unwrap();
        let header = format::Header { kind: 1, id: PageId(4), generation: Generation(1) };
        let mut page = vec![0; device.page_size()];
        let mut key = Vec::new();
        key::push_str(&mut key, "assignment");
        key::push_i64(&mut key, 42);
        format::encode(&mut page, header, &key).unwrap();
        device.write_page(header.id, &page).unwrap();
        page.fill(0);
        device.read_page(header.id, &mut page).unwrap();
        assert_eq!(format::decode(&page), Ok((header, key.as_slice())));
    }
}

mod view_subscription;
pub use view_subscription::{ViewSource,ViewSubscription,ViewError};

mod covering;
mod statistics;
pub use statistics::{CollectionStatistics,FieldStatistics};

mod projection_delta;
pub use projection_delta::{ProjectionEvent,ProjectionCursor,ProjectionError};

mod blobs;
pub use blobs::{BlobStore,BlobRef,BlobError};

mod synchronization;
pub use synchronization::{SyncStore,SyncError,ImportResult,OutboxEntry};
