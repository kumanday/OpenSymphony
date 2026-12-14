---
type: topic-doc
area: query-packs
visibility: public
last_memory_sync: 2026-12-14T17:32:08.990391+00:00
---

# Query Packs

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Parser and query-pack versions identify the rules used to extract symbols and references.

**Verification.** Compare those versions and the file digest before reusing an indexed result.

**Failure mode.** Reusing facts across a query-pack change can retain obsolete matches.

[`crates/opensymphony-code-intel/src/lib.rs`](../crates/opensymphony-code-intel/src/lib.rs) · [PR #230](https://github.com/kumanday/OpenSymphony/pull/230) · [PR #213](https://github.com/kumanday/OpenSymphony/pull/213) · [PR #211](https://github.com/kumanday/OpenSymphony/pull/211)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
