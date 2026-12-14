---
type: topic-doc
area: runtime
visibility: public
last_memory_sync: 2026-12-14T17:32:08.998944+00:00
---

# Runtime

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The recent activity window retains bounded event summaries. Consecutive fragments can share a display row while the cursor advances.

**Verification.** Send a long message in small chunks and inspect both the final row and the last event ID.

**Failure mode.** Treating each fragment as a complete message can push earlier tool results out of the window.

[`crates/opensymphony-domain/src/runtime.rs`](../crates/opensymphony-domain/src/runtime.rs) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #238](https://github.com/kumanday/OpenSymphony/pull/238) · [PR #237](https://github.com/kumanday/OpenSymphony/pull/237)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
