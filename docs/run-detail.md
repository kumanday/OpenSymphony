---
type: topic-doc
area: run-detail
visibility: public
last_memory_sync: 2026-12-14T17:32:08.997086+00:00
---

# Run Detail

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The selected run determines which file diff and Activity transcript the Inspector displays.

**Verification.** Select two runs quickly while the first request is delayed. Confirm that the Inspector follows the second run.

**Failure mode.** A late response can belong to the previous selection even if its network request succeeded.

[`packages/ui-core/src/app-shell.ts`](../packages/ui-core/src/app-shell.ts) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #240](https://github.com/kumanday/OpenSymphony/pull/240) · [PR #217](https://github.com/kumanday/OpenSymphony/pull/217)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
