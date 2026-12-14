---
type: topic-doc
area: debugging
visibility: public
last_memory_sync: 2026-12-14T17:32:08.693022+00:00
---

# Debugging

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A debug session needs the issue identity and its retained conversation evidence.

**Verification.** Match the run, workspace and most recent conversation before inspecting a failure.

**Failure mode.** A reused workspace can contain output from an earlier attempt.

[`crates/opensymphony-cli/src/debug_session.rs`](../crates/opensymphony-cli/src/debug_session.rs) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231) · [PR #229](https://github.com/kumanday/OpenSymphony/pull/229) · [PR #228](https://github.com/kumanday/OpenSymphony/pull/228)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
