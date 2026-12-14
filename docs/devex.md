---
type: topic-doc
area: devex
visibility: public
last_memory_sync: 2026-12-14T17:32:08.712188+00:00
---

# Devex

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The shared demo transport supplies repeatable task and activity data to the desktop workbench.

**Verification.** Open `?fixtures` and follow a task from the graph to its Inspector.

**Failure mode.** A successful fixture run leaves real gateway authentication and transport behavior untested.

[`packages/api-client/src/graph-viz-demo.ts`](../packages/api-client/src/graph-viz-demo.ts)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
