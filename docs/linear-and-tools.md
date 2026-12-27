# Linear and Tools

## 1. Boundary

OpenSymphony uses Linear in two different ways:

- the Rust orchestrator reads Linear through the internal `opensymphony_linear`
  module
- the coding agent reads and writes Linear through the repo-local GraphQL skill
  assets copied into the target repository

Scheduler correctness must never depend on agent-side ticket writes succeeding.

## 2. Orchestrator read adapter

The internal `opensymphony_linear` module is the only tracker adapter used by
the daemon.

It is responsible for:

- fetching active candidates for the configured project
- refreshing current state for already-running and parked issues
- reading issue text, comments and pull request links to decide whether a parked issue can resume
- reading terminal issues for startup cleanup
- normalizing GraphQL payloads into stable domain models
- serving gateway task graph reads with Linear-native parent, child, and
  blocker relationships
- loading gateway task graph issue details through project-scoped, paged Linear
  reads rather than per-identifier GraphQL lookups

Current workflow contract:

- `tracker.kind` must be `linear`
- `tracker.project_slug` stores Linear `Project.slugId` and remains the
  compatibility selector for legacy workflow files
- central configurations may also set `tracker.project_id` to the immutable
  Linear `Project.id`; when present, the orchestrator resolves that provider
  project first and uses its returned `slugId` for the existing project-scoped
  queries. A legacy-compatible configuration with a distinct non-empty
  `project_slug` falls back to that slug if the ID lookup returns no project;
  a typed central configuration normally keeps the provider ID and slug
  aligned, so an unresolved ID fails startup before polling. A resolved
  project without a `slugId` always fails startup.
- With both `LINEAR_CLIENT_ID` and `LINEAR_CLIENT_SECRET` set,
  `opensymphony run` obtains an OAuth token before resolving the workflow.
  The scheduler and workers use that token even if the launching shell has a
  personal key. Workers receive the bearer value as `LINEAR_API_KEY`.
  Keep the app's scopes at `read,write` across processes. [Linear revokes
  existing app tokens when scopes change](https://linear.app/developers/oauth-2-0-authentication).
  Reuse the injected token for diagnostics and limit read-only work to
  GraphQL queries.
- The scheduler, task graph and workpad readers share an OAuth session.
  When Linear rejects a query with HTTP 401 or `AUTHENTICATION_ERROR`,
  they request one replacement token and retry the query once. Concurrent
  readers share the replacement. Renewal attempts are at least a minute
  apart. This recovery path never repeats a mutation or replaces a personal
  API key. New worker launches receive the current token. Already running
  processes keep their original environment.
- Without the OAuth pair, configure `tracker.api_key` or export
  `LINEAR_API_KEY` for the target Linear workspace.
- the scheduler's Linear tracker client remains mandatory for `opensymphony run`;
  the gateway task graph reader is optional and, when unavailable, causes only
  the task graph endpoint to return `503`

Local scheduler polling keeps the 5s worker/snapshot tick, but Linear reads are
cadenced separately so a busy local workstation does not burn through the shared
Linear API quota:

- running issue state and managed repository labels are refreshed with the
  lightweight by-ID state query every 30s, so a binding mutation fences the
  claimed generation without waiting for the hourly full-detail pass; nested
  label pages are walked per issue before the binding is resolved, and archived
  children are included so parent neutrality is preserved during reconciliation
- dispatch discovery uses a lightweight active-issue summary query every 60s
- terminal cleanup reads run at startup and then every 5 minutes
- full-detail active issue reads run at startup, for selected dispatches, and
  then hourly

Multi-project central routing keeps the configured project identities as
parallel vectors rather than collapsing them into one scalar selector:

- `tracker.project_ids` and `tracker.project_slugs` remain index-aligned; each
  provider project ID is resolved to its current `slugId` before a project-
  scoped query, while legacy slug-only entries use their configured slug
  directly
- active candidates, lightweight active summaries, terminal cleanup reads,
  running-issue state refreshes, and project issue scans iterate every
  configured project and combine their paginated results before the scheduler
  or gateway consumes them
- running-issue state refreshes perform a bounded unscoped ID lookup for any
  tracked issue omitted by those project filters, so moving an issue out of
  the configured project set cannot leave stale execution state behind
- state-only issue snapshots carry Linear's project ID and slug; active
  reconciliation uses that identity to recompute repository routing and
  releases an issue immediately when it moves outside the configured project
  set; project identity drift also supersedes an active worker even when the
  selected repository remains unchanged so its project-scoped grant and
  conversation are not reused across projects
- the scalar `tracker.project_id`/`tracker.project_slug` fields remain the
  compatibility view for the first configured project; they do not limit a
  central multi-project poll to that one project
- gateway task-graph snapshots use the same combined project-scoped read and
  retain only requested nodes and relationships present in that snapshot;
  identifier lookups remain the bounded fallback for tracked issues that moved
  outside the configured project set

The lightweight dispatch query returns summary-shaped scheduler data only.
Selected candidates must be reloaded through bounded issue-by-identifier
full-detail lookups before workspace creation, prompt construction, or worker
launch. Detail refreshes are issued in bounded batches sized to the currently
available worker capacity, so blocked or stale candidates do not force a full
project rescan for every batch. A repository supersession removes the stopped
generation's workspace before the replacement claim is materialized.
Restart recovery backfills a missing binding in a legacy run manifest from the
current configured legacy repository before comparing generations for drift.

When Linear returns a rate-limit error with retry metadata longer than the
client's short retry backoff, the Linear client returns the error immediately
instead of sleeping inside the request. The inline retry boundary is the lower
of `tracker.retry_policy.max_backoff` and 30 seconds; longer reset windows are
handed to the scheduler. The scheduler records one shared Linear cooldown,
skips Linear reads until it expires, and continues draining worker updates and
publishing snapshots.

Important normalization rules:

- `blocked_by` is derived from `inverseRelations` entries whose relation type is
  `blocks`; gateway task graph responses filter these IDs to nodes present in
  the returned project snapshot so clients do not receive dangling graph edges
- `state_kind` is derived from Linear's stable workflow-state `type`; clients and
  caches must not infer categories from mutable display names such as
  "Human Review"
- `branch_name` comes from Linear `Issue.branchName` when present and is carried
  through tracker normalization so run-detail clients can show the same branch
  known to the scheduler
- `pr_urls` retains qualifying URLs from the 32 most recently updated Linear
  attachments containing `/pull/`, fetched in the issue query without historical
  attachment pagination. When more exist, hydration logs the truncation. The explicit
  `sourceType` must be GitHub or API (including links created by the agent-side
  GraphQL helper), and the URL must be an HTTPS pull-request URL in the
  `<owner>/<repo>/pull/<number>` shape. This accepts both github.com and
  GitHub Enterprise authorities; non-PR URL attachments are ignored for Run
  Detail PR metadata. `pr_url` remains the first qualifying URL as a
  compatibility projection for consumers that only display one pull request.
- Historical memory lookups use a separate read of active and archived
  attachments. The issue identifier and any captured project ID or slug must
  match. This read also accepts `oauthClient` links. It reports an incomplete
  lookup when more than 32 attachments match. Only PRs under the selected
  GitHub repository can supply merge evidence.
- `parent_id` comes from `parent.id`
- `parent` retains the parent identifier when Linear returns it, and gateway
  task graph nodes use that identifier as the client-facing `parent_id`; the
  gateway clears `parent_id` when that parent is outside the returned project
  snapshot so clients do not receive dangling hierarchy edges
- `sub_issues` comes from `children.nodes`
- gateway task graph `children` are filtered to nodes present in the returned
  project snapshot
- `state` remains the workflow-facing state name string used by
  `WORKFLOW.md`
- gateway task graph `root_ids` are the returned node identifiers whose Linear
  parent is absent or outside the returned node set; clients must not infer
  tracker hierarchy from fixture data or local fallbacks
- `repository_binding` is derived from managed `repo:<alias>` labels and the
  central repository inventory; project associations validate the binding but
  never provide a default. Parents keep this field unresolved and repository
  aliases are propagated through planning and conversion without storing
  remotes or workspace paths in Linear. Conversion removes stale managed
  `repo:*` labels before adding the current binding, while preserving unrelated
  labels; the converter-managed `area:*` namespace is replaced in the same
  operation so stale area labels do not accumulate. Label connections are
  paged before replacement, both for project snapshots and mapped issue
  lookups. When the final managed binding is removed from an existing issue,
  the conversion mutation explicitly sends an empty label list. Strict
  project-set packages must declare a non-empty alias inventory. If a publish
  mapping points to an issue outside the paged project snapshot, conversion
  fetches that issue's labels before replacing the managed subset so unrelated
  labels are not lost. Lightweight running-state snapshots also include a
  current child-presence bit, allowing the scheduler to neutralize a running
  task immediately when it becomes a parent. The planning-state and mapped
  issue detail queries also inspect existing child presence before the
  converter adds a repository label, so a stale Linear child cannot turn a
  formerly terminal issue into a repository-bound parent. Gateway task-graph
  and run-detail blockers retain the typed repository-binding diagnostic
  instead of collapsing every routing failure into a dependency message.

For parked work the observer matches PR links to the configured repository.
[GitHub observation](configuration.md#github-observation) has separate
authentication and rate limits. A confirmed conflict can resume work without
an edit or comment in Linear.

## 3. Agent-side Linear access

OpenSymphony 1.0.0 is GraphQL-only for agent-side Linear work.

Every initialized repository receives:

- `.agents/skills/linear/SKILL.md`
- `.agents/skills/linear/scripts/linear_graphql.py`
- `.agents/skills/linear/queries/*.graphql`
- `.agents/skills/linear/references/*.md`

Later, `opensymphony update` refreshes the template-managed `.agents/skills/`
tree in place for an existing target repo without rerunning the full bootstrap
flow.

The agent path is intentionally simple:

1. require `LINEAR_API_KEY`
2. choose a checked-in query file
3. pass variables as JSON
4. inspect the returned JSON

A worker shell can overwrite the token it inherited. Remove unconditional
`LINEAR_API_KEY` assignments from shell startup files such as `~/.zshrc`.
After changing them, start a fresh shell and restart the orchestrator to
refresh worker shell snapshots. To diagnose a mismatch, query
`viewer { organization { urlKey } }` in the worker and compare the returned
workspace with the issue's Linear URL. Never print the authorization header.

Example:

```bash
python3 .agents/skills/linear/scripts/linear_graphql.py \
  --query-file .agents/skills/linear/queries/issue_by_key.graphql \
  --variables '{"key":"COE-123"}'
```

## 4. Supported GraphQL workflows

The checked-in query assets cover the current repository-supported write and
inspection paths:

- issue create and follow-up issue creation
- issue body and metadata updates
- issue lookup by key or ID
- issue detail reads
- team workflow-state lookup
- issue transitions
- comment create and update
- issue relation creation
- GitHub PR attachment
- plain URL attachment
- project lookup by slug
- project overview/content updates
- project status create, update, and assignment
- upload bootstrapping through `fileUpload`
- schema introspection for mutation names and input shapes

If a new mutation is needed, prefer adding a checked-in query file and updating
the skill references instead of improvising large inline GraphQL strings in
prompts.

## 5. Why GraphQL-only

OpenSymphony previously carried a custom Linear bridge layer for agent-side
writes. That indirection is gone in 1.0.0.

The GraphQL-only design keeps the system smaller and easier to reason about:

- no extra local bridge process
- no duplicated tool contract to maintain
- no ambiguity about which Linear surface the agent should use
- full access to Linear capabilities without waiting for a narrower wrapper

## 6. Failure model

The expected behavior is:

- missing `LINEAR_API_KEY` is a real blocker for Linear operations
- GraphQL write failures do not change scheduler correctness
- the orchestrator continues to reconcile issue state from its own read adapter
- target-repo skills must treat a top-level GraphQL `errors` array as failure
- `opensymphony linear archive` is an operator command, not an agent-side write;
  it refuses to archive issues without fresh captured memory unless `--force`
  is supplied

## 7. Repository ownership

The relevant ownership boundaries are:

- `crates/opensymphony-linear/`
  - orchestrator-side GraphQL adapter module tree
- `crates/opensymphony-workflow/`
  - workflow validation module tree for Linear-related config
- `.agents/skills/linear/` in the template repo
  - agent-side GraphQL helper, query files, and references

OpenSymphony intentionally does not ship a second agent-side Linear server.

## 8. Validation

Before merging Linear-related changes:

- run `cargo test`
- run `cargo test --test init`
- run `cargo test --test update`
- initialize a sample repo with `opensymphony init`
- confirm the copied `.agents/skills/linear/` tree includes scripts, queries,
  and references
- update the same sample repo with `opensymphony update` and confirm changed or
  new template-managed Linear skill files sync cleanly
- smoke-test the helper with `queries/viewer.graphql`

## 9. Migration note

OpenSymphony 1.0.0 removed workflow-owned Linear bridge configuration.

If an older repository still contains `openhands.mcp`, remove that block and
use the repo-local Linear GraphQL helper assets with `LINEAR_API_KEY` instead.

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The orchestrator polls Linear directly. Workspace tools handle authorized tracker changes.

**Verification.** After a tracker edit, verify that a later poll observes the new state.

**Failure mode.** A successful agent request can precede the next scheduler reconciliation.

[`crates/opensymphony-linear/src/client.rs`](../crates/opensymphony-linear/src/client.rs) · [PR #158](https://github.com/kumanday/OpenSymphony/pull/158) · [PR #126](https://github.com/kumanday/OpenSymphony/pull/126) · [PR #83](https://github.com/kumanday/OpenSymphony/pull/83)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
