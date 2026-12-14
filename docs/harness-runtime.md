---
type: topic-doc
area: harness-runtime
visibility: public
last_memory_sync: 2026-12-14T17:32:08.730310+00:00
---

# Harness Runtime

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Each worker starts its selected harness inside the issue workspace.

**Verification.** Inspect a single-issue run and confirm its working directory and runtime route.

**Failure mode.** Starting an unrelated runtime on an ACP-only route adds a needless dependency.

[`crates/opensymphony-cli/src/orchestrator_run/backends.rs`](../crates/opensymphony-cli/src/orchestrator_run/backends.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
