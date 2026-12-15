# Maintenance

calamus check FILE opens an existing file under exclusive ownership and
validates both selectable roots, metadata/segments and committed feed.
A corrupt reachable page is a hard error. No silent repair.
ManagedCollection::verify_indexes audits logical secondary indexes;
rebuild_indexes explicitly rebuilds them in a transaction.

Database::backup_to pins a committed root and matching feed, bulk-loads
a fresh compact file, publishes the same generation, and atomically creates
a new destination by hard link. Never overwrites. Live source stays usable.
Destination namespace sync success is reported. Unsupported filesystems
return an error. CLI backup and compact require exclusive source open.
Compaction creates a new file, not in-place replacement. Close and validate
before application-controlled replacement. External blobs are excluded.

StorageStats and PagerStats are observational counters, not OS/device I/O.
Windows remains on serialized file I/O.
