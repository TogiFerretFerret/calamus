# Calamus 0.1.0-alpha.1 release candidate

Experimental development candidate, not a stable production release.
Use disposable data or retain an independent backup. The default engine
has no external runtime dependencies; reflection is opt-in. Comparison
and LMSpec integration workspaces are not in the published dependency graph.

## Compatibility

Before 1.0, APIs, binary formats, query behavior and crate boundaries may
change. Current durable format is CLMS v0 / SB02 / MD01 or MD02, with CAT1,
CF01 and ST01 logical encodings. SB01 files are unsupported. Never open an
updated database with an older binary unless compatibility is documented.
Use logical snapshot backups before upgrading. OCC is the reference; MVSG
remains experimental. No physical power-loss certification or Windows
namespace guarantee is claimed.

## Packaging and publication

The release-candidate workflow runs all-feature tests and Clippy, generates
rustdoc, builds local crate archives in an isolated staging copy and uploads
checksummed artifacts. The checked-in workspace remains publish=false.
The registry owner must verify crate names, ownership, dependency versions
and release gates before enabling publish. Packaging with no-verify is not
a substitute for checking packaged builds against published dependencies.
No registry publication is performed by this workflow. No token is required.
Publish dependency crates before dependents; publish facade and CLI last.

Production gates: independent isolation checks, physical power-loss tests,
representative workload replay, API/format review, migration and backup
verification, controlled performance measurements and registry permissions.
