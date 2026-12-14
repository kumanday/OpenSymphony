---
type: topic-doc
area: workspace-lifecycle
visibility: public
last_memory_sync: 2026-12-14T17:32:09.117895+00:00
---

# Workspace Lifecycle

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Parent and child workspaces can remain linked while integration or recovery still needs them.

**Verification.** Check child completion, parent capture acknowledgement and active leases before cleanup.

**Failure mode.** Removing an ancestor first can invalidate the checkout needed to finish a child.

[`crates/opensymphony-orchestrator/src/hierarchy.rs`](../crates/opensymphony-orchestrator/src/hierarchy.rs) · [PR #239](https://github.com/kumanday/OpenSymphony/pull/239) · [PR #238](https://github.com/kumanday/OpenSymphony/pull/238) · [PR #237](https://github.com/kumanday/OpenSymphony/pull/237)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
