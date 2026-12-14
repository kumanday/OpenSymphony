# Code Intelligence

OpenSymphony code intelligence is local, read-only context for agents. The
persistent code graph provides bounded discovery over the target-branch
baseline and, for a run, its workspace overlay. Targeted current-file parsing
with pinned Tree-sitter grammars remains the revalidation source of truth. The
system extracts symbols, diagnostics, references, and source-cited spans, then
renders that evidence through `memory.context`, `code.graph.context`, and the
read-only `code.ast.*` MCP tools.

Code intelligence does not replace source inspection or tests. Current files,
repository docs, and test results remain authoritative.

## Configuration

Code intelligence is enabled by default when memory is configured:

```yaml
code_intel:
  enabled: true
  ast:
    enabled: true
    max_file_bytes: 2097152
    max_files_per_request: 2000
    max_matches_per_request: 2000
    max_capture_bytes: 4096
```

The default request budget is 2,000 files. Explicit project settings remain
in effect. For a committed baseline, use [offline indexing](graph-upgrade.md#refresh-the-code-graph)
and inspect the returned revision and skipped paths.

The AST provider only loads built-in pinned grammar crates. Target repositories
cannot supply native grammar binaries.

## Provider Boundary

`opensymphony_code_intel` owns the rendered provider contract:
`CodeIntelProvider`, `CodeIntelArtifact`, `CodeIntelScope`, and
`CodeIntelSourceRef`. `opensymphony_memory` keeps its legacy `CodeIntelIndex`
and `CodeIntelArtifact` compatibility surface as an adapter around that contract
and converts provider errors into `MemoryError`, but AST and composite providers
do not import memory internals. The provider trait is `Send + Sync` for async
actor use. `CodebaseAnalyzer` implements the same provider trait as the
repository-summary fallback.

## Freshness

AST context is generated from the current worktree. Rendered artifacts include
content hash, parser version, query-pack version, path, and line range so agents
can tell what file state produced the context. Persisted code-intelligence rows
store metadata, hashes, spans, freshness, and snippet hashes; source snippets
are rendered from local files on demand.

There is no filesystem watcher in V1. Re-run `memory.context` after editing
source files.

In a central multi-repository catalog, persisted snapshots are addressed by
the configured canonical repository ID and commit. The memory server resolves
that ID to the registered checkout root; local filesystem paths are not
accepted as repository identity. A central catalog also rejects persistence
for repositories that are not present in the configured source registry.

## Target-branch repository snapshots

The Code Graph repository index is an explicit, server-side operation. Graph
MCP calls resolve enablement from the selected registered repository rather
than the catalog's default repository policy; `repo` and `repository` are
accepted as compatibility aliases but conflicting values are rejected before
scope authorization:

```text
POST /api/v1/code/repos/{repo_id}/index
code_index_repo(repoId)
```

The server resolves the configured repository root and target branch from the
target repository's `WORKFLOW.md`. It reads the selected commit through Git's
tree and blob objects, never accepts a client filesystem root, and never runs
target-repository code. The branch marker defaults to `develop` when it is not
present; `main`, `master`, and `origin/HEAD` are not implicit fallbacks.

Each completed run stores an immutable snapshot keyed by repository and commit,
including complete file membership. Parsed documents, symbols, edges,
diagnostics, and skipped-file coverage are persisted in bounded batches. When a
later target-branch commit exists, unchanged files reuse their prior snapshot
membership and only changed, added, or deleted paths are parsed or staled.
LadybugDB writes are serialized through the repository index writer; reads remain
available while a gateway request performs the background job.

An index run lists the tree once with `git ls-tree -l`, which also supplies
blob sizes, and streams file contents through one `git cat-file --batch`
process. It opens the index for writing twice: once to discard leftover staged
rows, read the previous snapshot, and record the running state, and once to
persist, compare, and promote. No index connection is held while files are
parsed. Rows are written with multi-row upserts, and stale marking for changed
paths runs as one statement per table.

The gateway returns `accepted`, `progress`, `completed`, `unavailable`, or
`failed` reports and journals progress/failure events plus `code_graph_updated`
after completion. This shared target-branch baseline is not the live truth for
an issue workspace; workspace-specific code belongs to the overlay/composite
graph path.

The web and desktop Code Graph surfaces expose this operation for an empty
store. The configured repository is discoverable before the first index, so an
operator can choose `Index repository` without an admin MCP call. Progress
reports include parsed and persisted coverage; skipped files and diagnostics
remain visible in the empty-state panel; failures are retryable. After
`code_graph_updated`, the client reloads the repository summary and baseline
snapshot, retaining the selected target revision in the provenance strip. If an
accepted/progress job completes while the event stream is unavailable, the
client polls repository summaries and recognizes the indexed baseline directly.

## Workspace overlays

Run-scoped code reads compose the pinned target-branch merge-base snapshot with
the owning issue workspace. Git changes are enumerated as committed, staged,
unstaged, untracked, and deleted paths; renames are represented as a tombstone
plus an added path. Only changed supported files are parsed, and parsed
records are reused by content hash within the process. Unsupported, oversized,
failed, and limit-skipped paths remain in `unanalyzed_files` coverage.

The composite is an ephemeral projection: baseline rows are never mutated and
no fake worktree revision is persisted. The gateway pins a run's comparison
base and scopes the projection by repository, run, workspace, base revision,
and workspace content digest. It is therefore safe for concurrent workspaces
to edit the same path. The run endpoints are:

```text
GET /api/v1/runs/{run_id}/code/graph
GET /api/v1/runs/{run_id}/code/diff-overlay
```

Both reads rebuild from the recoverable workspace after a process restart;
workspace removal makes the projection unavailable. There is no continuous
watcher or second per-workspace LadybugDB index.

## Agent Workflow

Use memory first, indexed discovery when the exact files are not known, and
live AST revalidation before edits:

```bash
opensymphony memory context --issue COE-123
# MCP: code.graph.context({repository, query|path|symbol, runId?, depth?, limit?})
opensymphony memory context --issue COE-123 \
  --paths crates/opensymphony-cli/src/memory.rs \
  --include-code-intel
```

Use `code.graph.context` to find likely symbols, callers, references, related
tests, and diagnostics without injecting the full repository graph into a
prompt. It returns bounded source citations and provenance for either the
indexed baseline or the supplied run's workspace overlay. The `runId` argument
is optional: omit it for a worker-granted baseline query, and supply it only
when the verified checkout overlay is needed. The server resolves
the repository and workspace; tool arguments cannot widen filesystem,
visibility, or snippet policies. Then read the cited files and run targeted
`memory.context --include-code-intel --paths ...` live scanning before changing
behavior and again after touched-file changes. Current source files and tests
remain authoritative over indexed evidence.

Worker grants with a nonempty checkout generation use that verified generation
for AST reads and run overlays. Generation-less legacy grants continue through
the registered repository source and legacy workspace path; they do not require
a checkout-generation manifest.

Generated, vendor, build, and cache directories such as `node_modules`,
`target`, `dist`, `build`, `.venv`, `.next`, `.turbo`, `vendor`, and
`generated` are skipped with trace warnings during directory traversal.
Explicitly requested files inside those directories are still parsed when they
stay inside the repo root and pass the configured limits. Oversized files are
skipped with trace warnings rather than failing the whole request.

## MCP Tools

When `code_intel.enabled` is true, `tools/list` exposes the read-only
`code.graph.context` indexed discovery tool. When `code_intel.ast.enabled` is
also true, it exposes these AST tools:

- `code.ast.status`
- `code.ast.outline`
- `code.ast.symbols`
- `code.ast.references`
- `code.ast.query`
- `code.ast.context`
- `code.ast.diagnostics`

`code.ast.query` accepts ad hoc Tree-sitter query text for local trusted use.
When an admin token is configured, it is admin-gated. All tools enforce the
configured file, match, and capture limits and run AST work off the async server
thread. `code.graph.context` is always read-only, bounded by depth and result
limits, returns parser/query-pack and freshness metadata with source
references, and never returns source snippets.

## Security

- Relative paths resolve under the configured repo root.
- Absolute paths and symlinks must canonicalize inside the repo root.
- Only built-in pinned grammars are trusted.
- The provider parses text and runs Tree-sitter queries only; it does not
  execute target-repo source, build scripts, package manager scripts, tests, or
  macros.
- Public docs should cite paths and line ranges, not private source snippets.

## Troubleshooting

- Empty AST output with a trace fallback usually means no paths were requested,
  the language is unsupported, or every requested file was skipped by limits.
- Parser diagnostics mean Tree-sitter recovered partial syntax; inspect the
  cited file before trusting symbol shape.
- Stale-looking context usually means the agent edited files after loading
  context. Re-run `memory.context --include-code-intel` for the touched paths.

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Tree-sitter provides syntax evidence for supported files. The composite provider retains a fallback for missing evidence.

**Verification.** Request a supported file and an unsupported one. Check both provider traces and the cited paths.

**Failure mode.** A parse with no symbols can hide a parser failure. Inspect diagnostics before concluding the file has no declarations.

[`crates/opensymphony-code-intel/src/lib.rs`](../crates/opensymphony-code-intel/src/lib.rs) · [PR #230](https://github.com/kumanday/OpenSymphony/pull/230) · [PR #213](https://github.com/kumanday/OpenSymphony/pull/213) · [PR #211](https://github.com/kumanday/OpenSymphony/pull/211)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
