---
type: topic-doc
area: workspace
visibility: public
last_memory_sync: 2026-12-14T17:32:09.075715+00:00
---

# Workspace

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Each issue receives a sanitized workspace under the configured root.

**Verification.** Create the workspace twice and verify that the second attempt reuses the expected directory.

**Failure mode.** A directory with the right name can still belong to another repository or checkout generation.

[`crates/opensymphony-workspace/src/manager.rs`](../crates/opensymphony-workspace/src/manager.rs) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #243](https://github.com/kumanday/OpenSymphony/pull/243) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
