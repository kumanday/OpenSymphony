---
type: topic-doc
area: developer-experience
visibility: public
last_memory_sync: 2026-12-14T17:32:08.701526+00:00
---

# Developer Experience

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The desktop fixture route lets contributors exercise graph navigation without a live daemon.

**Verification.** Build the desktop workspace and run `node scripts/validation/graph-browser.mjs --report-only`.

**Failure mode.** The validation script loads the built assets. Rebuild after changing the UI.

[`scripts/validation/graph-browser.mjs`](../scripts/validation/graph-browser.mjs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
