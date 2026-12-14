---
type: topic-doc
area: migration
visibility: public
last_memory_sync: 2026-12-14T17:32:08.920366+00:00
---

# Migration

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Migration stages the archive in a separate graph and verifies evidence before activation.

**Verification.** Run preflight, import and verify on a copy. Compare archive counts with the verified graph before activation.

**Failure mode.** A destination that already contains a graph requires inspection. Keep the original and its checkpoint.

[`crates/opensymphony-memory/src/migration.rs`](../crates/opensymphony-memory/src/migration.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
