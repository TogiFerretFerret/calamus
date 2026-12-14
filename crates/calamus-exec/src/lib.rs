//! Ordered reference query execution over an immutable tree view.

use calamus_plan::{Access, Plan};
pub use calamus_tree::Row;
use calamus_tree::Tree;
use calamus_txn::Snapshot;

pub fn execute(snapshot: &Snapshot, plan: &Plan) -> Vec<Row> {
    execute_tree(snapshot.tree(), plan)
}

/// Can also execute against a transaction's private view for read-own-writes.
pub fn execute_tree(tree: &Tree, plan: &Plan) -> Vec<Row> {
    let query = plan.query();
    let limit = query.limit.unwrap_or(usize::MAX);
    if limit == 0 {
        return Vec::new();
    }
    let candidates: Box<dyn Iterator<Item = (&[u8], &[u8])> + '_> = match plan.access() {
        Access::Point(key) => Box::new(tree.get(key).into_iter().map(move |v| (key.as_slice(), v))),
        Access::Prefix(prefix) => Box::new(tree.prefix(prefix)),
        Access::FullScan => Box::new(tree.scan()),
    };
    candidates.filter(|(key, value)| query.predicate.matches(key, value))
        .take(limit)
        .map(|(key, value)| (key.to_vec(), value.to_vec()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamus_plan::{Expr, Query, plan};

    #[test]
    fn residual_filter_precedes_limit() {
        let mut tree = Tree::default();
        tree.insert(b"a1".to_vec(), vec![0]);
        tree.insert(b"a2".to_vec(), vec![1]);
        tree.insert(b"a3".to_vec(), vec![1]);
        let p = plan(Query {
            predicate: Expr::And(Box::new(Expr::KeyPrefix(b"a".to_vec())), Box::new(Expr::ValueEq(vec![1]))),
            limit: Some(1),
        });
        assert_eq!(execute_tree(&tree, &p), vec![(b"a2".to_vec(), vec![1])]);
        let p = plan(Query { predicate: Expr::True, limit: Some(0) });
        assert!(execute_tree(&tree, &p).is_empty());
    }
}
