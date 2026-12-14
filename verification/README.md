# Verification models

The graph crate exhaustively enumerates all forward-edge DAGs over four
vertices, all eligibility masks, and possible incoming/outgoing edges for a
future candidate. Eligible old vertices cannot be the target of future
edges. The model compares cycle admission with and without source
compaction. This is a bounded exhaustive executable proof obligation, not
an unbounded machine-checked proof of the production transaction engine.

Existing OCC and MVSG history tests compare observations and final states
against serial witnesses; Loom checks leadership and snapshot/pin models.

## Source compaction argument

Given a DAG G and a predecessor-closed removed set D, no retained vertex
can reach D. Every future candidate has snapshot generation at least the
oldest active base at compaction; a removed writer's version is visible.
For a removed read-only vertex there is no write to be invisible. Thus no
future graph edge may point into D. An added cycle cannot intersect D.
Deleting D preserves cycle admission for all future candidates. The graph
algorithm removes eligible sources repeatedly, which constructs exactly
such a predecessor-closed set. The argument assumes atomic pin acquisition,
monotonic snapshot publication and correct edge construction.

The full isolation/crash protocol has not been formally certified.
