//! Ordered query execution over a fallible page-backed snapshot.

use calamus_plan::{Access, Plan};
pub use calamus_tree::Row;
use calamus_tree::{Tree, TreeError};
use calamus_txn::Snapshot;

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
