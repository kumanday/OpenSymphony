---
type: topic-doc
area: tui
visibility: public
last_memory_sync: 2026-12-14T17:32:09.054864+00:00
---

# Tui

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The terminal UI consumes the control-plane view independently of the scheduler.

**Verification.** Compare the selected issue and running count with the source snapshot after a refresh.

**Failure mode.** Closing a viewing session must leave the scheduler’s work intact.

[`crates/opensymphony-tui/src/lib.rs`](../crates/opensymphony-tui/src/lib.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
