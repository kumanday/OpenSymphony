---
type: topic-doc
area: codex
visibility: public
last_memory_sync: 2026-12-14T17:32:08.625731+00:00
---

# Codex

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The local Codex adapter normalizes app-server notifications before clients render them.

**Verification.** Follow an item from its start notification through completion using both the turn ID and item ID.

**Failure mode.** Two commands can interleave their output within a single turn.

[`crates/opensymphony-codex/src/lib.rs`](../crates/opensymphony-codex/src/lib.rs) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #207](https://github.com/kumanday/OpenSymphony/pull/207) · [PR #206](https://github.com/kumanday/OpenSymphony/pull/206)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
