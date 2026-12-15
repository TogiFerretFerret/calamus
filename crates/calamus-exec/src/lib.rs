//! Ordered query execution over a fallible page-backed snapshot.

use calamus_plan::{Access, Plan};
pub use calamus_tree::Row;
use calamus_tree::{Tree, TreeError};
use calamus_txn::{Snapshot, Transaction, TxnError};

pub fn execute(snapshot: &Snapshot, plan: &Plan) -> Result<Vec<Row>, TreeError> {
    execute_tree(snapshot.tree(), plan)
}

pub fn execute_tree(tree: &Tree, plan: &Plan) -> Result<Vec<Row>, TreeError> {
    let query = plan.query();
    let limit = query.limit.unwrap_or(usize::MAX);
    if limit == 0 { return Ok(Vec::new()); }
    let candidates: Box<dyn Iterator<Item = Result<Row, TreeError>>> = match plan.access() {
        Access::Point(key) => Box::new(tree.get(key)?.map(|v| Ok((key.clone(), v))).into_iter()),
        Access::Prefix(prefix) => Box::new(tree.prefix(prefix)),
        Access::FullScan => Box::new(tree.scan()),
    };
    let mut rows = Vec::new();
    for candidate in candidates {
        let (key, value) = candidate?;
        if query.predicate.matches(&key, &value) {
            rows.push((key, value));
            if rows.len() == limit { break; }
        }
    }
    Ok(rows)
}
/// Execute on a transaction's logical view, recording the complete access
/// predicate, even when a residual filter or limit discards candidates.
pub fn execute_transaction(tx: &Transaction, plan: &Plan) -> Result<Vec<Row>, TxnError> {
    let query = plan.query();
    let limit = query.limit.unwrap_or(usize::MAX);
    if limit == 0 { return Ok(Vec::new()); }
    let candidates = match plan.access() {
        Access::Point(key) => tx.get(key)?.map(|v| (key.clone(), v)).into_iter().collect(),
        Access::Prefix(prefix) => tx.prefix(prefix)?,
        Access::FullScan => tx.scan()?,
    };
    Ok(candidates.into_iter().filter(|(k, v)| query.predicate.matches(k, v)).take(limit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamus_plan::{Expr, Query, plan};

    #[test]
    fn residual_filter_precedes_limit() {
        let mut tree = Tree::default();
        tree.insert(b"a1".to_vec(), vec![0]).unwrap();
        tree.insert(b"a2".to_vec(), vec![1]).unwrap();
        tree.insert(b"a3".to_vec(), vec![1]).unwrap();
        let p = plan(Query {
            predicate: Expr::And(Box::new(Expr::KeyPrefix(b"a".to_vec())), Box::new(Expr::ValueEq(vec![1]))),
            limit: Some(1),
        });
        assert_eq!(execute_tree(&tree, &p).unwrap(), vec![(b"a2".to_vec(), vec![1])]);
        let p = plan(Query { predicate: Expr::True, limit: Some(0) });
        assert!(execute_tree(&tree, &p).unwrap().is_empty());
    }
}

mod relational;
pub use relational::{Relation, RelError, JoinKind, Aggregate, join, join_budgeted, aggregate, RelPlan, execute_relation};

mod streaming;
pub use streaming::{MemoryBudget,stream_equijoin,execute_multiway};

mod external_sort;
pub use external_sort::{SortKey,SortError,external_sort};
