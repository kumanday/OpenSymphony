---
type: topic-doc
area: template
visibility: public
last_memory_sync: 2026-12-14T17:32:09.014961+00:00
---

# Template

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Workflow prompts render against the values available at dispatch.

**Verification.** Render a fixture with one missing variable and inspect the validation error.

**Failure mode.** An undefined variable can prevent a worker from receiving its task.

[`crates/opensymphony-workflow/src/template.rs`](../crates/opensymphony-workflow/src/template.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
