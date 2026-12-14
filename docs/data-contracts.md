---
type: topic-doc
area: data-contracts
visibility: public
last_memory_sync: 2026-12-14T17:32:08.692535+00:00
---

# Data Contracts

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Gateway payloads carry schema versions shared by the Rust service and TypeScript clients.

**Verification.** Round-trip the same fixture through both consumers when changing a field.

**Failure mode.** Adding a required field on one side can break clients reading older snapshots.

[`crates/opensymphony-gateway-schema/src/lib.rs`](../crates/opensymphony-gateway-schema/src/lib.rs)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
