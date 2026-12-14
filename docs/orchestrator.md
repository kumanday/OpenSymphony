---
type: topic-doc
area: orchestrator
visibility: public
last_memory_sync: 2026-12-14T17:32:08.983940+00:00
---

# Orchestrator

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

One scheduler owns claims, running attempts and retries. Workers report outcomes through the scheduler’s update path.

**Verification.** Trace a retry from the failed attempt to the next claim and confirm that the old worker has released its slot.

**Failure mode.** A late completion from a previous attempt must not terminate its replacement.

[`crates/opensymphony-orchestrator/src/scheduler.rs`](../crates/opensymphony-orchestrator/src/scheduler.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
