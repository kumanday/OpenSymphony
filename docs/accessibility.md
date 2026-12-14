---
type: topic-doc
area: accessibility
visibility: public
last_memory_sync: 2026-12-14T17:32:08.593211+00:00
---

# Accessibility

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The graph exposes labels as focusable HTML controls alongside the canvas.

**Verification.** Use Tab and Enter to select an area, then check that Escape returns to the previous level.

**Failure mode.** A painted label can appear clickable even when keyboard focus cannot reach it.

[`packages/ui-core/src/knowledge-graph-renderer.ts`](../packages/ui-core/src/knowledge-graph-renderer.ts) · [PR #217](https://github.com/kumanday/OpenSymphony/pull/217) · [PR #216](https://github.com/kumanday/OpenSymphony/pull/216) · [PR #212](https://github.com/kumanday/OpenSymphony/pull/212)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
