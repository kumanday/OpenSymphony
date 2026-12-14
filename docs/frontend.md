---
type: topic-doc
area: frontend
visibility: public
last_memory_sync: 2026-12-14T17:32:08.720425+00:00
---

# Frontend

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Desktop and web mount the same shell over different transports.

**Verification.** Switch tasks during a slow Activity refresh and confirm that the old reply cannot replace the new selection.

**Failure mode.** A response can arrive after the user switches tabs or closes a run.

[`packages/ui-core/src/app-shell.ts`](../packages/ui-core/src/app-shell.ts) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #240](https://github.com/kumanday/OpenSymphony/pull/240) · [PR #217](https://github.com/kumanday/OpenSymphony/pull/217)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
