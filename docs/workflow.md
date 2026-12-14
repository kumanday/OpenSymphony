---
type: topic-doc
area: workflow
visibility: public
last_memory_sync: 2026-12-14T17:32:09.074702+00:00
---

# Workflow

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The loader separates YAML settings from the prompt body before resolving the workflow.

**Verification.** Validate the front matter and render the prompt with a representative issue.

**Failure mode.** A malformed delimiter can move settings into the prompt or prevent parsing.

[`crates/opensymphony-workflow/src/loader.rs`](../crates/opensymphony-workflow/src/loader.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
