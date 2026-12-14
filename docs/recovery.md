---
type: topic-doc
area: recovery
visibility: public
last_memory_sync: 2026-12-14T17:32:08.991453+00:00
---

# Recovery

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A durable ACP session record identifies the selected route and the state of the last submission.

**Verification.** Restart after interrupting a request and verify whether the host can reconcile it before sending another prompt.

**Failure mode.** An uncertain submission can still be running in the original session.

[`crates/opensymphony-acp/src/durable.rs`](../crates/opensymphony-acp/src/durable.rs) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #243](https://github.com/kumanday/OpenSymphony/pull/243) · [PR #242](https://github.com/kumanday/OpenSymphony/pull/242)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
