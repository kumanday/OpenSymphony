---
type: topic-doc
area: control
visibility: public
last_memory_sync: 2026-12-14T17:32:08.691114+00:00
---

# Control

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The control plane exposes scheduler snapshots and accepts explicit operator commands.

**Verification.** Compare a snapshot before and after a command and check the scheduler acknowledgement.

**Failure mode.** A transport accepting a message does not establish that execution stopped.

[`crates/opensymphony-control/src/lib.rs`](../crates/opensymphony-control/src/lib.rs) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #243](https://github.com/kumanday/OpenSymphony/pull/243)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
