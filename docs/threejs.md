---
type: topic-doc
area: threejs
visibility: public
last_memory_sync: 2026-12-14T17:32:09.053865+00:00
---

# Threejs

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The graph scene uses its own projection math. The test compares it with the Three.js reference.

**Verification.** Check the same points under multiple camera transforms and viewport sizes.

**Failure mode.** A small coordinate error at the origin can become a visible offset near the edge of the canvas.

[`packages/ui-core/__tests__/knowledge-graph-scene.test.ts`](../packages/ui-core/__tests__/knowledge-graph-scene.test.ts) · [PR #197](https://github.com/kumanday/OpenSymphony/pull/197)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
