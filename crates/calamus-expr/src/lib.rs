//! Minimal expression IR over encoded keys and values.

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Expr {
    True,
    KeyEq(Vec<u8>),
    KeyPrefix(Vec<u8>),
    ValueEq(Vec<u8>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

impl Expr {
    pub fn matches(&self, key: &[u8], value: &[u8]) -> bool {
        match self {
            Self::True => true,
            Self::KeyEq(expected) => key == expected,
            Self::KeyPrefix(prefix) => key.starts_with(prefix),
            Self::ValueEq(expected) => value == expected,
            Self::And(a, b) => a.matches(key, value) && b.matches(key, value),
            Self::Or(a, b) => a.matches(key, value) || b.matches(key, value),
            Self::Not(expr) => !expr.matches(key, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boolean_composition() {
        let expr = Expr::And(
            Box::new(Expr::KeyPrefix(b"a".to_vec())),
            Box::new(Expr::Not(Box::new(Expr::ValueEq(vec![0])))),
        );
        assert!(expr.matches(b"ab", &[1]));
        assert!(!expr.matches(b"ab", &[0]));
        assert!(!expr.matches(b"b", &[1]));
    }
}

mod typed;
pub use typed::{Compare, Predicate, TypedExpr, FieldPredicate};
