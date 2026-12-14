---
type: topic-doc
area: testing
visibility: public
last_memory_sync: 2026-12-14T17:32:09.015937+00:00
---

# Testing

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Deterministic fixtures exercise the scheduler and runtime boundaries without live provider credentials.

**Verification.** Run the fixture tests first, then record the exact provider version and operation for any live check.

**Failure mode.** A simulated response cannot prove that an installed agent supports the requested operation.

[`crates/opensymphony-testkit/src/lib.rs`](../crates/opensymphony-testkit/src/lib.rs) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241) · [PR #163](https://github.com/kumanday/OpenSymphony/pull/163) · [PR #162](https://github.com/kumanday/OpenSymphony/pull/162)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
