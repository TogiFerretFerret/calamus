# RFC 0011 — query planning and execution

TypedQuery builds predicate, ordering, projection, distinct, limit and
candidate-row budget (default 100000). Validate schema before execution.
Rule planner extracts conjunctive comparisons, consumes consecutive
leading index equality fields, then optional range bounds on the next
field. Strict bounds use encoded prefix successor. It can intersect
multiple selective indexes by primary ID. OR and NOT remain residuals.
No cost-based selectivity statistics are assumed.

Execution registers every accessed range and record lookup in the
transaction, before evaluating residuals. Full predicate is always
evaluated. Stable output order is requested field order then primary ID;
without explicit order, primary ID. Top-k partitions candidates before
sorting the retained rows. Projection/distinct precede limit for projected
results. Candidate budgets reject excessive rows rather than returning
partial results; they are not byte or CPU limits.

Relational execution offers bounded materialized hash, merge and temporary
ordered-index equijoins and grouped count, checked i64 sum, min and max.
Composable RelPlan trees execute over scalar projections. ManagedCollection::index_join probes an actual persistent index, with predicate tracking. An integrated cross-collection optimizer, streaming operators, byte budgets, cardinality statistics, cost planning and order-elision remain future work.

The streaming projection API visits primary-key-ordered visible rows,
merging snapshot and overlay without materializing the complete range.
Early stop still registers the full access predicate. Query byte limits
account encoded candidate data and scalar payloads; arbitrary codec
allocations, temporary copies and allocator overhead are not fully bounded.
join_collections chooses a persistent-index probe for small left inputs
and an unrestricted indexed right input; otherwise hash or merge joins.
This is a two-collection heuristic, not a general multiway cost optimizer.
