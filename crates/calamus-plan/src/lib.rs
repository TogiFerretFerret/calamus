//! Rule-based point, prefix and full-scan planning.
//! The complete predicate is retained as a residual filter.

pub use calamus_expr::Expr;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Query {
    pub predicate: Expr,
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Access {
    Point(Vec<u8>),
    Prefix(Vec<u8>),
    FullScan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    access: Access,
    query: Query,
}

impl Plan {
    pub fn access(&self) -> &Access {
        &self.access
    }

    pub fn query(&self) -> &Query {
        &self.query
    }
}

fn access_for(expr: &Expr) -> Access {
    match expr {
        Expr::KeyEq(key) => Access::Point(key.clone()),
        Expr::KeyPrefix(prefix) => Access::Prefix(prefix.clone()),
        Expr::And(a, b) => match (access_for(a), access_for(b)) {
            (a @ Access::Point(_), _) | (_, a @ Access::Point(_)) => a,
            (Access::Prefix(a), Access::Prefix(b)) => {
                Access::Prefix(if a.len() >= b.len() { a } else { b })
            }
            (a @ Access::Prefix(_), _) | (_, a @ Access::Prefix(_)) => a,
            _ => Access::FullScan,
        },
        _ => Access::FullScan,
    }
}

pub fn plan(query: Query) -> Plan {
    Plan { access: access_for(&query.predicate), query }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conjunction_selects_point_but_or_scans() {
        let point = Expr::KeyEq(b"a".to_vec());
        let value = Expr::ValueEq(vec![1]);
        let a = plan(Query { predicate: Expr::And(Box::new(point.clone()), Box::new(value.clone())), limit: None });
        assert_eq!(a.access(), &Access::Point(b"a".to_vec()));
        let b = plan(Query { predicate: Expr::Or(Box::new(point), Box::new(value)), limit: None });
        assert_eq!(b.access(), &Access::FullScan);
    }
}

mod typed;
pub use typed::{TypedQuery, QuerySpec, TypedPlan, IndexAccess, Order, PlanError, plan_typed};

mod multiway;
pub use multiway::{JoinEdge,RelationEstimate,JoinOrder,JoinOrderError,optimize_join_order};
