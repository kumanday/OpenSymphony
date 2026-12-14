---
type: topic-doc
area: openhands-runtime
visibility: public
last_memory_sync: 2026-12-14T17:32:08.930378+00:00
---

# Openhands Runtime

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The runtime mirror combines WebSocket updates and the REST backlog after readiness.

**Verification.** Disconnect and reconnect during a tool call. Check the event IDs and the terminal execution state.

**Failure mode.** A reconnect can replay observations that the client already received.

[`crates/opensymphony-openhands/src/runtime_mirror.rs`](../crates/opensymphony-openhands/src/runtime_mirror.rs) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
