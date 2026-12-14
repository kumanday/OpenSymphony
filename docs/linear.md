---
type: topic-doc
area: linear
visibility: public
last_memory_sync: 2026-12-14T17:32:08.887507+00:00
---

# Linear

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Linear responses become typed issue records before the scheduler evaluates them.

**Verification.** Compare state, priority and blockers on a normalized issue with the tracker response.

**Failure mode.** An issue can have an eligible state and an unfinished dependency at the same time.

[`crates/opensymphony-linear/src/normalize.rs`](../crates/opensymphony-linear/src/normalize.rs) · [PR #233](https://github.com/kumanday/OpenSymphony/pull/233) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231) · [PR #229](https://github.com/kumanday/OpenSymphony/pull/229)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
