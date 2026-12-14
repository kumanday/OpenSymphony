---
type: topic-doc
area: task-packets
visibility: public
last_memory_sync: 2026-12-14T17:32:09.014534+00:00
---

# Task Packets

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A task needs an unambiguous identity and explicit dependencies before it can enter the work graph.

**Verification.** Read a compiled task alongside its predecessor list and verify the expected repository.

**Failure mode.** A title copied between projects is insufficient to identify a dependency.

[`crates/opensymphony-planning/src/compiler/domain.rs`](../crates/opensymphony-planning/src/compiler/domain.rs) · [PR #229](https://github.com/kumanday/OpenSymphony/pull/229)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
