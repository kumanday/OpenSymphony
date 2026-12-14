---
type: topic-doc
area: security
visibility: public
last_memory_sync: 2026-12-14T17:32:09.002236+00:00
---

# Security

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Workspace creation resolves an issue key under the configured workspace root.

**Verification.** Exercise traversal, separator and symlink cases in the workspace tests.

**Failure mode.** A lexical prefix check alone can miss a path that resolves outside the root.

[`crates/opensymphony-workspace/src/paths.rs`](../crates/opensymphony-workspace/src/paths.rs) · [PR #236](https://github.com/kumanday/OpenSymphony/pull/236) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
