# RFC 0012 — commit-driven subscriptions

The transaction coordinator registers dependency selectors and captures a
snapshot atomically under the state mutex. Selectors are all, exact key,
prefix or half-open range. A successful group publication intersects
accepted write keys with selectors and nonblockingly signals each matching
subscriber via a capacity-one mailbox. Aborts and failed publications
do not signal. Full mailbox coalesces; dead registrations are removed.
No subscriber callback runs under the commit lock.

A raw subscription emits initial Snapshot, then Delta from last observed
generation to a coherent newer snapshot. Unlimited predicates can update
materialized rows directly using committed feed changes through that
snapshot's generation; limited results reexecute and diff. A feed gap emits
ResetRequired with replacement rows. Typed projection subscription
registers before opening its first transaction, observes catalog and
collection prefixes, and reexecutes at a coherent generation. Unchanged
projections suppress delivery; replacement events refer to last delivered
generation. Schema mismatch is an error requiring resubscription.

Notifications are pushed; result computation is consumer-driven (recv or
try_next), not a background thread. Point/prefix selectors use indexed dispatch; broad/range selectors are scanned and dead registrations are pruned. Typed queries prefilter change batches by filter, projection and ordering fields. Interval-tree range dispatch remains a future optimization. Subscription
result memory is separate from the bounded mailbox.

ViewSubscription adapts typed filtered projections to IncrementalView.
Equijoins recompute affected join-key buckets; aggregates recompute affected
groups; top-k maintains ordered keys. Feed gaps rebuild from one coherent
snapshot. Batch application validates and coalesces mutations, records an undo journal
of changed input IDs, stages affected output buckets, and installs them only
after resource checks. Errors restore touched inputs; no whole-view clone
is required. Affected buckets may still be large and event delivery may
materialize the full visible result.
