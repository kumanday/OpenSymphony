---
type: topic-doc
area: process-protocol
visibility: public
last_memory_sync: 2026-12-14T17:32:08.988499+00:00
---

# Process Protocol

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The ACP host correlates replies with outstanding requests while processing session notifications.

**Verification.** Exercise a tool update between a prompt and its response, then repeat with a cancelled turn.

**Failure mode.** A notification is independent of the outstanding response and must not complete the wrong request.

[`crates/opensymphony-acp/src/host.rs`](../crates/opensymphony-acp/src/host.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
