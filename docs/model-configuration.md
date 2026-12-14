---
type: topic-doc
area: model-configuration
visibility: public
last_memory_sync: 2026-12-14T17:32:08.921444+00:00
---

# Model Configuration

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The workflow selects the model and names the environment variables used by the chosen credential adapter.

**Verification.** Check the resolved model and streaming settings before creating a conversation.

**Failure mode.** An existing conversation may retain its launch profile after a configuration change.

[`crates/opensymphony-workflow/src/resolve.rs`](../crates/opensymphony-workflow/src/resolve.rs) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
