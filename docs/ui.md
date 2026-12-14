---
type: topic-doc
area: ui
visibility: public
last_memory_sync: 2026-12-14T17:32:09.056185+00:00
---

# Ui

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The shared renderer reconciles existing elements when refreshing the view.

**Verification.** Keep a command expanded and focused while another activity row arrives.

**Failure mode.** Replacing the whole pane can reset focus, selection and scroll position.

[`packages/ui-core/src/dom-morph.ts`](../packages/ui-core/src/dom-morph.ts) · [PR #197](https://github.com/kumanday/OpenSymphony/pull/197) · [PR #196](https://github.com/kumanday/OpenSymphony/pull/196)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
