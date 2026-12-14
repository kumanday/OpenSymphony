---
type: topic-doc
area: provider
visibility: public
last_memory_sync: 2026-12-14T17:32:08.989510+00:00
---

# Provider

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

A workflow can select a harness independently of its provider and model settings.

**Verification.** Validate the chosen profile against the local executables and credentials before dispatch.

**Failure mode.** Provider-specific options can be invalid under another route.

[`crates/opensymphony-workflow/src/model.rs`](../crates/opensymphony-workflow/src/model.rs) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
