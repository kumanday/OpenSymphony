---
type: topic-doc
area: web
visibility: public
last_memory_sync: 2026-12-14T17:32:09.063308+00:00
---

# Web

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The browser uses the selected connection profile to reach the gateway.

**Verification.** Switch profiles and confirm that the new snapshot and subsequent events belong to the same host.

**Failure mode.** A delayed response from the old host can otherwise appear under the new profile.

[`apps/web/src/profile-controller.ts`](../apps/web/src/profile-controller.ts)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
