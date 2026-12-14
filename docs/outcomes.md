---
type: topic-doc
area: outcomes
visibility: public
last_memory_sync: 2026-12-14T17:32:08.985346+00:00
---

# Outcomes

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A parent integration run evaluates the combined result of the child changes.

**Verification.** Check each child revision against the recorded integration inputs and inspect the parent verification result.

**Failure mode.** Passing each child independently leaves interactions between their changes untested.

[`crates/opensymphony-orchestrator/src/parent_integration.rs`](../crates/opensymphony-orchestrator/src/parent_integration.rs) · [PR #239](https://github.com/kumanday/OpenSymphony/pull/239) · [PR #238](https://github.com/kumanday/OpenSymphony/pull/238) · [PR #237](https://github.com/kumanday/OpenSymphony/pull/237)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
