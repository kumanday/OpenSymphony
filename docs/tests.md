---
type: topic-doc
area: tests
visibility: public
last_memory_sync: 2026-12-14T17:32:09.052804+00:00
---

# Tests

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Scheduler regression tests exercise state transitions with controlled tracker inputs.

**Verification.** Run `cargo test --locked --test scheduler` and inspect the claim and retry assertions for the affected case.

**Failure mode.** A terminal transition can release capacity even if an old worker still has a queued notification.

[`crates/opensymphony-orchestrator/tests/scheduler.rs`](../crates/opensymphony-orchestrator/tests/scheduler.rs) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
