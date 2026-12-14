---
type: topic-doc
area: codex-runtime
visibility: public
last_memory_sync: 2026-12-14T17:32:08.638771+00:00
---

# Codex Runtime

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The worker processes notifications while awaiting JSON-RPC responses.

**Verification.** Send a message delta before the turn-start response and verify that Activity shows it once.

**Failure mode.** A reader that waits only for its response ID can discard live updates.

[`crates/opensymphony-cli/src/orchestrator_run/backends.rs`](../crates/opensymphony-cli/src/orchestrator_run/backends.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
