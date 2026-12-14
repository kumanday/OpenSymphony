---
type: topic-doc
area: evidence
visibility: public
last_memory_sync: 2026-12-14T17:32:08.719526+00:00
---

# Evidence

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A capture links a work item to a specific repository, changed paths and cited pull requests.

**Verification.** Check the merge revision and the repository on each citation before using it to explain a change.

**Failure mode.** Two repositories can have the same pull request number.

[`crates/opensymphony-memory/src/capture_graph.rs`](../crates/opensymphony-memory/src/capture_graph.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
