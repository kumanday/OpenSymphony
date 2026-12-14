---
type: topic-doc
area: verifiers
visibility: public
last_memory_sync: 2026-12-14T17:32:09.062858+00:00
---

# Verifiers

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Parent verification belongs to the combined repository revision.

**Verification.** Match the recorded integration inputs to the tested revision before accepting a result.

**Failure mode.** A later child update can make an earlier verification result stale.

[`crates/opensymphony-orchestrator/src/parent_integration.rs`](../crates/opensymphony-orchestrator/src/parent_integration.rs) · [PR #239](https://github.com/kumanday/OpenSymphony/pull/239) · [PR #238](https://github.com/kumanday/OpenSymphony/pull/238) · [PR #237](https://github.com/kumanday/OpenSymphony/pull/237)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
