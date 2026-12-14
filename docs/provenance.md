---
type: topic-doc
area: provenance
visibility: public
last_memory_sync: 2026-12-14T17:32:08.989041+00:00
---

# Provenance

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Repository ownership travels with each migrated capture. The importer checks that evidence belongs to its declared source.

**Verification.** Inspect the repository, merge identity and work item together when tracing an archived claim.

**Failure mode.** A matching issue key alone cannot establish that two source records are interchangeable.

[`crates/opensymphony-memory/src/migration.rs`](../crates/opensymphony-memory/src/migration.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
