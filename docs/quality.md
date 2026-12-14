---
type: topic-doc
area: quality
visibility: public
last_memory_sync: 2026-12-14T17:32:08.989899+00:00
---

# Quality

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

CI builds the Rust test binaries and exercises the shared UI separately.

**Verification.** Inspect the test and lint jobs for the same commit, then verify any browser-specific behavior.

**Failure mode.** An earlier successful run can refer to a commit before the latest fix.

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
