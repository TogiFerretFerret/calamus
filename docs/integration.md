# Reference integration without Talon

The independent integrations/lmspec workspace consumes actual generated
Rust messages from hawk-2/LMSpec at a pinned revision. Local descriptor
marker types bridge foreign generated types into DynamicRecord without
requiring LMSpec or Tonic in the default engine. Synthetic fixtures only:
no accounts, provider requests or application UI.

Resource keys include provider ID, instance ID, kind and opaque resource ID.
Dynamic decoding retains unknown fields; generated runtimes may discard
them before conversion. Recommended collections: courses and sections;
assignments indexed by section/due/publication; student assignments by
assignment/student/effective deadline; submissions and grades by
assignment/student/revision; tasks and planner blocks by local ID/time;
workload estimates by assignment/algorithm version; drafts by local ID.
Verify actual descriptor paths and uniqueness policy in the application.

SyncStore.import checks the previous opaque checkpoint, stages provider
mutations and advances the cursor in one transaction. Duplicate next
checkpoints are already applied under the provider's uniqueness contract.
Incomplete pages do not imply deletion. SyncStore.local_edit commits local
record changes and idempotency-keyed messages together. Acknowledge only
after server confirmation, matching payload. IDs must never be reused.
Retry policy, authorization, provider capabilities and conflict resolution
are application responsibilities. Run cargo test --manifest-path
integrations/lmspec/Cargo.toml with Buf installed.

Backups include managed rows and retained feed but not external blobs.
Provision blob directories durably; publish files before committing
references. Orphans require application-coordinated offline collection.
