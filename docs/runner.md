---
type: topic-doc
area: runner
visibility: public
last_memory_sync: 2026-12-14T17:32:08.998396+00:00
---

# Runner

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The worker resolves a harness route for each attempt and launches it in the issue checkout.

**Verification.** Verify the selected profile, working directory and attempt number in a test run.

**Failure mode.** A shared working directory can make one issue observe another issue’s edits.

[`crates/opensymphony-cli/src/orchestrator_run/backends.rs`](../crates/opensymphony-cli/src/orchestrator_run/backends.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
