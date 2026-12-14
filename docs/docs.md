---
type: topic-doc
area: docs
visibility: public
last_memory_sync: 2026-12-14T17:32:08.712386+00:00
---

# Docs

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Topic sync rebuilds each affected section from all active captures for that topic.

**Verification.** Run `opensymphony memory sync-docs --dry-run` and inspect the proposed targets before writing.

**Failure mode.** Filtering by one issue selects topics. Each selected topic can include evidence from other issues.

[`crates/opensymphony-memory/src/docs_sync.rs`](../crates/opensymphony-memory/src/docs_sync.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
