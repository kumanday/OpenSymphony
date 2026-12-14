---
type: topic-doc
area: experiments
visibility: public
last_memory_sync: 2026-12-14T17:32:08.720008+00:00
---

# Experiments

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The shared graph fixture holds the topology constant across rendering experiments.

**Verification.** Compare screenshots at the same viewport, scale and motion preference.

**Failure mode.** A layout change can look like a rendering regression if the fixture changed between runs.

[`packages/graph/src/viz-fixture.ts`](../packages/graph/src/viz-fixture.ts)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
