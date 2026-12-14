---
type: topic-doc
area: gateway
visibility: public
last_memory_sync: 2026-12-14T17:32:08.721491+00:00
---

# Gateway

## Code Graph repository indexing

The repository index route is a server-side, bounded job:

```text
POST /api/v1/code/repos/{repo_id}/index
```

It resolves the configured repository and `WORKFLOW.md` target branch, reads
the target commit's Git tree/blob objects, and persists an immutable snapshot.
The request does not accept a filesystem root and indexing never executes
repository code. A first response is `accepted`; background progress and the
terminal `completed`, `unavailable`, or `failed` result are written to the event
journal. Completion also emits `code_graph_updated`. Re-indexing a later commit
parses only changed/added paths, records deletions as stale current rows, and
retains older snapshot membership for revision queries.

The Tauri `code_index_repo` command is a thin native mirror of this route and
uses the same DTOs and event behavior. The persistent index is a target-branch
baseline, not an issue-workspace overlay.

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The gateway reports available harnesses and exposes the current control-plane view.

**Verification.** Compare `/api/v1/capabilities` with the selected run’s negotiated capabilities.

**Failure mode.** Adapter availability alone cannot confirm that a particular local agent is installed.

[`crates/opensymphony-gateway/src/lib.rs`](../crates/opensymphony-gateway/src/lib.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
