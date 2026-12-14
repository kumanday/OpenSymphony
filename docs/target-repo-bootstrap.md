---
type: topic-doc
area: target-repo-bootstrap
visibility: public
last_memory_sync: 2026-12-14T17:32:09.013477+00:00
---

# Target Repo Bootstrap

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Initialization prepares a project for the selected workflow and target branch.

**Verification.** Review the generated configuration and the target branch in `WORKFLOW.md` before the first run.

**Failure mode.** A copied workflow can retain another repository’s branch or workspace settings.

[`crates/opensymphony-cli/src/init_repo.rs`](../crates/opensymphony-cli/src/init_repo.rs) · [PR #186](https://github.com/kumanday/OpenSymphony/pull/186) · [PR #185](https://github.com/kumanday/OpenSymphony/pull/185) · [PR #184](https://github.com/kumanday/OpenSymphony/pull/184)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
