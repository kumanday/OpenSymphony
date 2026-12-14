---
type: topic-doc
area: scheduler
visibility: public
last_memory_sync: 2026-12-14T17:32:09.001782+00:00
---

# Scheduler

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Candidate selection checks workflow state, blocking relationships and available capacity before dispatch.

**Verification.** Use two eligible issues and one available slot to verify priority and tie-breaking behavior.

**Failure mode.** A child blocked by an unfinished issue must remain queued even if it has higher priority.

[`crates/opensymphony-orchestrator/src/selection.rs`](../crates/opensymphony-orchestrator/src/selection.rs) · [PR #233](https://github.com/kumanday/OpenSymphony/pull/233)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
