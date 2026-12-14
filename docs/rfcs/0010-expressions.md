# RFC 0010 — typed predicates

TypedExpr<R> wraps schema-validated Predicate. FieldRef<R,T> produces
Eq/Ne/Lt/Le/Gt/Ge comparisons using T: FieldValue, combined by And/Or/Not.
True is the identity filter. Runtime validation also checks hand-built
IR field names and types. Null is a regular null-first scalar, not SQL
three-valued logic. Record extraction must agree with declared metadata.
Ordering and equality match RFC 0004. Raw Expr remains separate.
No textual parser, arithmetic expression engine or implicit coercion.
