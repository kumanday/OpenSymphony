---
type: topic-doc
area: harness
visibility: public
last_memory_sync: 2026-12-14T17:32:08.729933+00:00
---

# Harness

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The public harness contract separates adapter capabilities from individual launch settings.

**Verification.** Compare the chosen route with the features advertised by its adapter.

**Failure mode.** An unsupported operation should surface an explicit capability gap before dispatch.

[`crates/opensymphony-domain/src/harness.rs`](../crates/opensymphony-domain/src/harness.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
