//! Poll-based live-query reference implementation.
//! Each poll observes a coherent committed snapshot. Intermediate generations
//! may be coalesced. No push notifications, dependency registry or event log.

use calamus_exec::{Row, execute};
use calamus_plan::Plan;
use calamus_txn::{Database, TxnError};
use calamus_types::Generation;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Insert(Row),
    Delete(Row),
    Update { before: Row, after: Row },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Delta {
    pub from: Generation,
    pub to: Generation,
    pub changes: Vec<Change>,
}

pub struct LiveQuery {
    db: Database,
    plan: Plan,
    generation: Generation,
    rows: Vec<Row>,
}

impl LiveQuery {
    pub fn subscribe(db: Database, plan: Plan) -> Result<Self, TxnError> {
        let snapshot = db.snapshot()?;
        let rows = execute(&snapshot, &plan)?;
        Ok(Self { db, plan, generation: snapshot.generation(), rows })
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn poll(&mut self) -> Result<Option<Delta>, TxnError> {
        let snapshot = self.db.snapshot()?;
        let to = snapshot.generation();
        if to == self.generation {
            return Ok(None);
        }
        let next = execute(&snapshot, &self.plan)?;
        let changes = diff(&self.rows, &next);
        let from = self.generation;
        self.rows = next;
        self.generation = to;
        Ok(Some(Delta { from, to, changes }))
    }
}

fn diff(before: &[Row], after: &[Row]) -> Vec<Change> {
    let old: BTreeMap<_, _> = before.iter().map(|(k, v)| (k, v)).collect();
    let new: BTreeMap<_, _> = after.iter().map(|(k, v)| (k, v)).collect();
    let mut changes = Vec::new();
    for (key, value) in &old {
        let row = ((*key).clone(), (*value).clone());
        match new.get(key) {
            None => changes.push(Change::Delete(row)),
            Some(next) if next != value => changes.push(Change::Update {
                before: row,
                after: ((*key).clone(), (**next).clone()),
            }),
            _ => {}
        }
    }
    for (key, value) in &new {
        if !old.contains_key(key) {
            changes.push(Change::Insert(((*key).clone(), (*value).clone())));
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamus_plan::{Expr, Query, plan};

    #[test]
    fn reports_committed_changes_only() {
        let db = Database::default();
        let mut txn = db.begin().unwrap();
        txn.put(b"a".to_vec(), vec![1]).unwrap();
        txn.commit().unwrap();
        let mut live = LiveQuery::subscribe(db.clone(), plan(Query { predicate: Expr::True, limit: None })).unwrap();
        let mut txn = db.begin().unwrap();
        txn.put(b"a".to_vec(), vec![2]).unwrap();
        txn.put(b"b".to_vec(), vec![3]).unwrap();
        assert_eq!(live.poll().unwrap(), None);
        txn.commit().unwrap();
        let delta = live.poll().unwrap().unwrap();
        assert_eq!(delta.from, Generation(1));
        assert_eq!(delta.to, Generation(2));
        assert_eq!(delta.changes, vec![
            Change::Update { before: (b"a".to_vec(), vec![1]), after: (b"a".to_vec(), vec![2]) },
            Change::Insert((b"b".to_vec(), vec![3])),
        ]);
        let mut txn = db.begin().unwrap();
        txn.delete(b"a").unwrap();
        txn.commit().unwrap();
        assert_eq!(live.poll().unwrap().unwrap().changes, vec![Change::Delete((b"a".to_vec(), vec![2]))]);
    }
}

mod push;
pub use push::{Subscription, QueryEvent, SubscriptionError};

mod incremental;
pub use incremental::{IncrementalView,ViewSpec,InputChange,ViewStats};
