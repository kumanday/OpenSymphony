---
type: topic-doc
area: mcp
visibility: public
last_memory_sync: 2026-12-14T17:32:08.894038+00:00
---

# Mcp

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Memory tools resolve requests within the caller’s allowed repository and project scopes.

**Verification.** Query a known dependency and confirm the returned scope before using its evidence.

**Failure mode.** Expanding a search to other projects can mix records with identical issue keys.

[`crates/opensymphony-cli/src/memory.rs`](../crates/opensymphony-cli/src/memory.rs) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #239](https://github.com/kumanday/OpenSymphony/pull/239) · [PR #238](https://github.com/kumanday/OpenSymphony/pull/238)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
