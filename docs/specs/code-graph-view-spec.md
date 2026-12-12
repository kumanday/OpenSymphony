# Code Graph technical specification

**Draft · 11 December 2026 · Shared desktop and web clients**

Client and gateway engineers should use this document to implement and
verify code exploration and diff review. The [screen design](graph-visualization-design.md)
defines the common work area. The [shared visualization engine](graph-visualization-engine.md)
owns rendering and input for Code Graph and [Knowledge Graph](llm-wiki-graph-view-spec.md).
The [AST specification](opensymphony_tree_sitter_ast_spec.md) owns parsing and
source identity.

## 1. Summary

An operator can enter from a run's diff or explore an indexed repository.
The same planar map, search rail, relationship card, path controls, reader
and navigation history support both journeys. Code Graph shows the
direction, confidence, freshness and scope of each result. A reader must be
able to tell an exact indexed reference from a possible call, and a baseline
record from a change in a run workspace.

## 2. Implementation context

The code intelligence provider extracts structure and diagnostic records
with Tree-sitter. Coverage varies by language. LadybugDB stores versioned
files, symbols, relationships, diagnostics and snapshot membership. Use the
scoped graph service and gateway schema for repository lists, graphs, symbol
detail, run outlines, indexing reports and diff overlays.

Keep the existing `CodeGraphAdapter` boundary for fixtures, HTTP and Tauri
native commands. `CodeGraphState` owns repository, run, filters, selected
symbol, depth, revisions, indexing progress and request state. Use a typed
code projection into the common scene. Preserve domain-specific IDs, edge
confidence and the overlay throughout that projection.

## 3. Goals

- Open the enclosing symbol from a changed line in two interactions or fewer.
- Show a useful repository overview without fetching every symbol.
- Follow incoming references, callees, tests and imports with visible
  direction, confidence and unresolved targets.
- Compare base and head records, changed links and affected neighbors,
  including coverage limits.
- Follow authorized issue and memory references, then resume the same review.
- Keep visual behavior and rendering dependencies consistent across clients.

## 4. Boundaries

Treat topology as review evidence. A new connection carries no policy verdict.
Keep Code Graph read-only except for the explicit, authorized indexing action.
Do not execute repository code, add a filesystem watcher or initiate a model
call during navigation. Preserve the existing agent-facing memory and AST
tools. The renderer cannot establish type resolution, runtime behavior, test
success or which context an agent actually received.

Positions belong to the active repository and structural query. Reuse them
through camera, style and filter changes. No global pinned layout or
cross-session position database is required. Renames and moves across symbol
keys remain separate removal and addition records unless supported by a
producer.

## 5. Users and workflows

### 5.1 Review a change

Open an enclosing symbol from the run diff. View its neighborhood with
the matching overlay and inspect changed links, inbound references, tests
and skipped files. Return to the original hunk without losing scroll or
selection.

### 5.2 Explore a repository

Enter Atlas, activate a directory, open a file and select a symbol. Follow
a labeled edge or trace a path between loaded records. Use Back to return
to the previous extent. Consult the
[Code Graph walkthrough](graph-visualization-design.md#code-graph-walkthrough)
for the example with mixed confidence.

### 5.3 Check a source

Open a code reference from a capsule. Verify the repository, path, span,
revision and freshness. A file-only match opens File. Look for related
work in the reader. A claim that an agent used that source requires separate
run evidence.

## 6. Product shape

### 6.1 Shared workspace

The compact shell and full-height map use the shared desktop breakpoints.
The rail holds repository, search, horizontal mode controls, filter summary
and the structure list or selected reader. Keep target revision, view
provenance, skipped coverage and truncation visible at the top of the rail.
The lower-left map control shows scope and depth, or base and head for a
comparison. Place the same zoom and fit controls, map key and anchored
relationship card as Knowledge Graph.

### 6.2 Mounting

Keep `data-graph-view="code"` alongside Task Graph and Knowledge Graph.
A single renderer instance owns the active viewport. Release its scene on
a surface change and restore the appropriate session state on return. Clear
hover, pending paints and pointer capture. Keep the prior task, run, diff
and evidence panes independent of symbol selection.

### 6.3 Modes

| View | Data request | Interaction |
| --- | --- | --- |
| Atlas | `mode=atlas` with directory aggregation | Open the active repository. Expand a directory, then request a file. |
| File | `mode=file` with a validated relative path | Group symbols under their containers. Show imports where returned. |
| Neighborhood | `mode=neighborhood` with a symbol key and depth 1 or 2 | Center the target. Use incoming and outgoing groups with an explicit second hop. |
| Diff | Matching snapshot and `CodeDiffOverlay` for a run or revision pair | Compare base and head, filter changes and trace affected symbols. |

Diff is a client view. The snapshot wire contract has three modes. Do not
send `mode=diff` to the graph endpoint. A revision-only comparison without
a matching graph can still show the returned delta list and evidence.
Disable unavailable actions with a reason. Keep **Tests** as a filter preset.

### 6.4 Run context and standalone browsing

Standalone Code Graph and Knowledge Graph use the same rail-to-reader
transition. A run entry also retains Run Detail and its evidence inspector.
In a wide window dock the diff below the map and let the user resize or
collapse it. Switch to **Map** and **Diff** tabs if the remaining plot would
be shorter than the compact minimum. The return control names the originating
issue and file. Preserve the selected hunk, scroll, active tab and run.

### 6.5 Scope and coverage

Keep Atlas aggregated, File scoped and Neighborhood bounded. A directory
activation may show the returned child aggregates or request a supported
path scope. If a record lacks an expansion target, show its available
members and explain the limit. Do not synthesize an endpoint or fetch the
whole repository. Distinguish omitted server rows, hidden filters and visual
grouping in both the map and accessible summary.

### 6.6 Repository and revision scope

Resolve a single canonical repository per scene. Keep the run ID and
repository ID together on run-specific requests. For a parent spanning
repositories, choose an available repository explicitly before querying
an ambiguous target. Isolate baseline, workspace and comparison caches.
Show a repository picker when no unambiguous default exists.

An unindexed repository opens with **Index repository** where permitted.
Show progress, failure diagnostics and Retry, or explain why indexing is
unavailable. Refresh the baseline on completion. Preserve the existing
bounded polling fallback when progress events stop. Browsing and switching
graphs never initiate indexing on their own.

## 7. Graph model

Use the AST records returned by the gateway.

### 7.1 Nodes

| Kind | Backing record | Notes |
| --- | --- | --- |
| Repository scope | `repo_id` from the selected repository | Context above the scene, outside the node kind enum |
| `directory` | derived from `code_documents` paths | Containment and scoped expansion |
| `file` | `code_documents` row | Carries language, freshness and diagnostic counts when available |
| `symbol` | `code_symbols` row | Primary record, styled by symbol kind |
| `community` | computed server-side | Directory grouping or explicit aggregate when available |

Show diagnostic count and severity on the owning node. Keep the full
diagnostics in the reader. Resolve signature, spans, container chain and
provenance from the selected record and its authorized detail.

### 7.2 Edges

Keep the provider's verb, direction, confidence and resolution status
independent. Common relations include `contains`, `imports`, `exports`,
`calls`, `references`, `implements`, `extends`, `tests` and `configures`.

| Confidence | Meaning | Stroke |
| --- | --- | --- |
| `exact` | Provider reports a precise relationship in this index | Solid |
| `syntactic` | Syntax indicates the relation | Dashed |
| `heuristic` | A convention or heuristic suggests the relation | Dotted |

A known target may still have syntactic or heuristic confidence. Use
`unresolved` for resolution status and `target_hint` for a supplied hint.
An unresolved target has no navigable symbol identity. Never upgrade the
confidence from a name match or visual proximity.

### 7.3 Two-tier symbol identity

Use the producer's `symbol_id` for a specific record and `symbol_key` for
logical identity across line and content changes. The key incorporates
repository, path, language, kind, enclosing container names and symbol name.
Ingestion disambiguates duplicate definitions with deterministic ordinals.
Treat the key as opaque on the client. Never reconstruct it from a name,
line number or signature. Keep base and head IDs, source spans and hashes
distinct even when the logical key matches.

A renamed or moved symbol can change key. Render the producer's removal
and addition accurately. Never guess a rename from similar snippets.

### 7.4 Cross-graph references

Use the reader's related issue and memory chips. Resolve them on demand
through the authorized symbol detail. A concept may be scoped to work or
cite a file, symbol or other source. Show the supplied match basis if known.
A run touching a file does not establish a semantic relationship to every
symbol in that file.

A permitted chip opens its home surface through the existing task, memory
or code navigation handle. Preserve the caller's location. A stale chip
stays labeled. Do not merge the memory and code wire formats or silently
expand the viewer's access.

## 8. Data contracts

The [LadybugDB memory service](ladybug-memory-architecture.md) binds each
published code snapshot to its repository, commit and analysis fingerprint.
Use the returned graph generation, symbol version and evidence path when
opening an affected decision. Keep unresolved call sites as hints.

Keep the Rust and TypeScript gateway schemas synchronized for HTTP, native
commands and fixtures. The examples below illustrate wire shapes. Read the
actual DTOs for optional fields and bounds.

### 8.1 Repo list

```
GET /api/v1/code/repos
```

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "repos": [
    {
      "repo_id": "opensymphony",
      "display_root": "OpenSymphony",
      "languages": ["rust", "typescript"],
      "document_count": 1240,
      "symbol_count": 18420,
      "edge_count": 96110,
      "freshness": "current",
      "indexed_at": "2026-07-02T00:00:00Z"
    }
  ]
}
```

### 8.2 Graph snapshot

```
GET /api/v1/code/repos/{repo_id}/graph?mode=atlas&aggregate=directory
GET /api/v1/code/repos/{repo_id}/graph?mode=file&path=crates/opensymphony-cli/src/memory.rs
GET /api/v1/code/repos/{repo_id}/graph?mode=neighborhood&symbol_key=...&depth=1
```

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "repo_id": "opensymphony",
  "mode": "neighborhood",
  "cursor": {"sequence": 512, "partition": "code-graph:opensymphony"},
  "nodes": [
    {
      "id": "sym:...symbol_key...",
      "kind": "symbol",
      "symbol_kind": "function",
      "label": "run_context",
      "symbol_key": "...",
      "symbol_id": "...",
      "path_display": "crates/opensymphony-cli/src/memory.rs",
      "language": "rust",
      "container_chain": ["memory"],
      "signature": "async fn run_context(...)",
      "span": {"start_line": 954, "start_col": 0, "end_line": 990, "end_col": 1},
      "freshness": "current",
      "diagnostic_count": 0,
      "diagnostic_severity": null,
      "metrics": {"in_degree": 3, "out_degree": 5, "community_id": "dir:crates/opensymphony-cli"}
    }
  ],
  "edges": [
    {
      "id": "edge:...",
      "kind": "calls",
      "source_id": "sym:...symbol_key...",
      "target_id": "sym:...symbol_key...",
      "confidence": "syntactic",
      "unresolved": false,
      "target_hint": null
    }
  ],
  "communities": [],
  "truncation": {"nodes_dropped": 0, "edges_dropped": 0, "reason": null},
  "filters_applied": [],
  "generated_at": "2026-07-02T00:00:00Z"
}
```

Request directory aggregation. The current repository Atlas handler
rejects `aggregate=community`. It returns bounded path nodes derived from
documents. Use available membership records and the current path prefix to
expand a directory within that result. File requests need an actual document
path. A complete drill through capped directories would require a bounded
directory listing or a scoped Atlas extension. Expose this limitation in
the reader. Do not infer missing documents or call File with a directory.

Preserve `truncation` and the server's original reason. Exclude stale records
by default and mark them visibly on `include_stale=true`. Label any stale
records a provider returns, including comparison records.

### 8.3 Symbol detail

```
GET /api/v1/code/repos/{repo_id}/symbols/{symbol_key}
```

Use the identity pair, signature, spans, container chain, current freshness,
source hashes, parser version, query-pack version, index time, diagnostics
and edge summary when supplied. Fetch permitted snippets and related work
through this detail response. Avoid mixing baseline detail with workspace
evidence. If detail provenance cannot be matched to the viewed revision,
keep the snapshot record visible and identify the separate detail scope.

### 8.4 Run-scoped endpoints

Run-scoped endpoints resolve a worktree on the server. Use `repo_id` where
needed to disambiguate a repository. The graph endpoint accepts the scoped
graph options for that run.

```
GET /api/v1/runs/{run_id}/code/graph?repo_id=opensymphony&mode=neighborhood&symbol_key=...&depth=1
```

```
GET /api/v1/runs/{run_id}/code/outline?file_path=packages/ui-core/src/diff.ts
```

An outline lists symbol keys, names, kinds, spans, selection spans and
container chains in one touched file. Use it for the enclosing-symbol
resolution in section 11.1.

```
GET /api/v1/runs/{run_id}/code/diff-overlay
```

Resolve the run comparison on the server and return the overlay from
section 10.3. Match the diff pane's merge base and workspace head.

```
GET /api/v1/code/repos/{repo_id}/diff-overlay?base_revision=...&head_revision=...
```

Use this route for supported indexed revision pairs. If either side is
missing, report the gap and keep the corresponding source view reachable.

```
POST /api/v1/code/repos/{repo_id}/index
```

Operator-triggered, bounded repository indexing (equivalent to admin
`memory.ingest_code_intel` with `persist=true`), local-trusted by default and
admin-gated in hosted mode. The server resolves the configured repository root
and the target branch marker in `WORKFLOW.md`. Clients never provide arbitrary
filesystem roots. The indexer reads the selected Git tree and blob
objects without executing target-repository code and persists an immutable
repository/commit snapshot with complete membership and skipped coverage.

The initial response reports `accepted`. Background progress and terminal
`completed`, `unavailable`, or `failed` reports are journaled. A later commit
reuses unchanged file membership, parses changed or added paths, records
deletions in the current read model, and emits `code_graph_updated` only after a
completed snapshot is available. Label the indexed target-branch baseline separately from the run workspace.

### 8.5 Events

The gateway event journal carries `code_graph_updated`.

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "repo_id": "opensymphony",
  "head_revision": "head-rev",
  "cursor": {"sequence": 513, "partition": "code-graph:opensymphony"},
  "updated_at": "2026-07-02T00:01:00Z"
}
```

Treat the event as invalidation for the named repository. Coalesce reads
and verify the requested run and comparison revisions before applying
any response. The replay cursor must not seed the layout.

Repository indexing also journals `code_index_progress` with the serialized
`CodeIndexReport` for accepted/progress/completed/unavailable states and
`code_index_failed` for terminal failures. Consumers can use these reports for
bounded counts and diagnostics. Refresh the graph on completion.

### 8.6 Tauri native commands

Desktop graph reads preserve the HTTP data contracts. Pass native arguments
in camelCase, including `repoId`, `runId`, `filePath`, `symbolKey`, `includeStale`,
`baseRevision` and `headRevision` where applicable. Keep native policy
enforcement on each read.

| Command | Response |
| --- | --- |
| `code_repos` | `CodeRepoList` |
| `code_graph`, `run_code_graph` | `CodeGraphSnapshot` |
| `code_symbol_detail` | `CodeSymbolDetail` |
| `run_code_outline` | `CodeFileOutline` |
| `code_diff_overlay`, `run_code_diff_overlay` | `CodeDiffOverlay` |
| `code_index_repo` | `CodeIndexReport` |

## 9. Rendering architecture

### 9.1 One engine for memory and code

Use the [shared Canvas 2D engine](graph-visualization-engine.md) with
HTML-in-Canvas and its DOM fallback. Reuse the same worker, spatial index,
camera transforms, label solver, pointer and keyboard handling, reader
shell, callout placement and lifecycle. Code supplies typed records,
style channels, query intents and reader sections. Neither the code projector
nor the diff layer owns a drawing loop.

Map code nodes to visual roles without casting symbol kinds to memory kinds.
Keep node and edge IDs, `symbol_key`, `symbol_id`, raw relation name,
freshness, confidence, diagnostics, path, revision side and change status
available for selection. Normalize singular and plural relation verbs for
display and filtering only. Preserve unknown kinds verbatim in details.

### 9.2 Layout presets

| View | Shared preset | Code-specific rule |
| --- | --- | --- |
| Atlas | Cluster | Use the returned directories and groups. Label every small group. Tile dense sibling groups into expandable parents with counts. |
| File | Hierarchy | Place definitions under their file and container chain, using source order within a container. Group external references at the boundary. |
| Neighborhood | Directional | Traverse inbound and outbound edges separately from the selected logical key. Put both directions on the same mark for reciprocal neighbors. |
| Diff | Current preset plus change styling | Anchor common records. Add base-only and head-only marks in unoccupied slots near their container. Preserve anchors while toggling the overlay. |

Order equal-depth neighbors by kind, path and stable key. Place a record
reachable from both sides once, using shortest distance and a deterministic
tie break. Draw reciprocal links as separate curves with distinct arrows.
Keep self-references as loops. Terminate traversal on visited keys and the
requested depth. A change of query scope can reposition the graph. Filtering
the loaded set should preserve the positions of surviving records.

### 9.3 Link visibility and tracing

Use the [code mark vocabulary](graph-visualization-design.md#code-graph-marks).
Always preserve the line pattern for confidence. Label the active link's
verb, direction and confidence in the card and reader. Bundle parallel edges
only when their direction, verb, confidence and comparison side agree.
Offer expansion and counts. Keep unresolved stubs out of path finding.

**Trace to…** searches the authorized, filtered loaded graph using a bounded
shortest-path search, at most six links. Default to stored direction, with a
separate incoming traversal option. Among equal-length paths, prefer the one with the highest minimum
confidence, then break ties by stable key. Show the weakest confidence and each hop's actual
confidence. Use “Call path” only for homogeneous calls. A mixed path reads
“Relationship path”. A missing result in truncated data means no path was
found in the loaded records.

The path layer adds stop numbers and a translucent emphasis beneath the real
edges. Selection, hover, path and impact styling must never erase arrowheads,
confidence dashes, stale rims or change badges. When space is limited,
prioritize the selected symbol, route stops and nearby changes. Move
secondary annotations into the reader and keep the key available.

## 10. Diff overlay

Compare a specific pair of revisions or a run's workspace with its baseline.
Keep both identities visible and preserve the plain diff when code evidence
is missing.

### 10.1 Delta classification

The server compares the indexed run base and parsed worktree head.
For each logical symbol, distinguish `added` (head only), `removed` (base
only) and `modified` (changed content). Use the supplied `edge_key` to
associate edge changes. Preserve `edge_id` and source spans for provenance.
A line-only shift does not imply a topology change. Accept `added`,
`removed`, `retargeted`, `confidence_changed` and `changed`.

Directory, module and community deltas summarize direction, edge kinds,
confidence and unresolved counts. Keep them separate from symbol counts.

### 10.2 Blast radius

Show the supplied inbound and outbound counts and entries separately.
Inbound callers and references are potential dependents. Outbound entries
are dependencies of the selected symbol. Keep the producer's distance, path,
edge kind and confidence. An absent or truncated list cannot prove that a
change has no impact. A test link indicates a structural relationship only.

### 10.3 Overlay DTO

```
GET /api/v1/code/repos/{repo_id}/diff-overlay?base_revision=...&head_revision=...
GET /api/v1/runs/{run_id}/code/diff-overlay
```

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "repo_id": "opensymphony",
  "base_revision": "9d64a69",
  "head_revision": "c2f78d1",
  "added_symbols": [
    {
      "symbol_key": "...",
      "status": "added",
      "after": {"symbol_id": "...", "kind": "function", "name": "newCommand", "path_display": "packages/ui-core/src/diff.ts", "container_chain": [], "span": {"start_line": 42, "start_col": 0, "end_line": 60, "end_col": 1}, "freshness": "current"}
    }
  ],
  "removed_symbols": [],
  "modified_symbols": [],
  "edge_deltas": [],
  "module_connection_deltas": [],
  "blast_radius": [],
  "unanalyzed_files": ["assets/logo.svg"],
  "truncation": {"nodes_dropped": 0, "edges_dropped": 0, "reason": null},
  "generated_at": "2026-07-02T00:00:00Z"
}
```

List unsupported, skipped or otherwise unanalyzed files under
`unanalyzed_files`. Never report complete coverage when the response is
partial. Distinguish missing measurements from measured zeroes.

### 10.4 Rendering

- The Run Detail summary opens Diff. Count added, removed and modified
  symbols from the matching overlay. Label partial results. Show changes in
  diagnostics only if both sides supply comparable diagnostics.
- Join symbol sides once by canonical repository and logical key. Show
  removed records as hollow, base-only marks. Their reader uses the base
  span and disables unsupported current-source actions. Show updated
  before/after signature or span only when both records exist.
- Project `edge_deltas` by logical edge key. Retargeting shows the old
  endpoint and the new endpoint with before and after labels.
  Confidence changes show both values. Keep the normal stroke pattern for
  each side and mark differences with badges.
- Use `module_connection_deltas` for directory, module and community counts.
  Preserve kind, confidence and unresolved counts. Report the comparison
  scope, dropped records and unanalyzed files beside the visual summary.
- Expose the same facts in the rail's delta table. Hide the overlay on
  repository, run or revision mismatch. A missing overlay leaves File and
  Neighborhood usable with an explicit baseline or unavailable label.

## 11. Interaction requirements

### 11.1 Diff-pane symbol navigation (anchor flow)

1. Start with a changed file in the active run diff.
2. Request the matching run outline once per file and content revision.
   Map a changed head line to the innermost enclosing span. Resolve
   deletion-only regions on the base side or fall back to the file.
3. Put a keyboard-accessible graph button beside the first changed line
   of each symbol region. Hover or focus can highlight the region and name
   the symbol. Offer **Open symbol in Code Graph** in the context menu and
   **Open file in Code Graph** in the file header where supported.
4. Activating the affordance opens the symbol's neighborhood with the
   corresponding run overlay. Preserve the review state described in
   section 6.4. Keyboard activation follows the same path.
5. Match the outline to the run, repository, selected path and diff content.
   A mismatched or missing head record opens the available file or
   clearly labeled base record. A deleted line must never resolve to an
   unrelated head symbol by line proximity.

### 11.2 Navigation, search and deep links

Use the [shared interaction model](graph-visualization-engine.md#6-interaction-and-navigation).
Search names, paths and signatures among loaded records. Label that scope
explicitly. Repository-wide search requires an authorized, bounded provider.
The current graph adapter has no dedicated repository-wide search operation.

Keep the strict `opensymphony://code/` routes for Atlas, files, symbols and
revision pairs. Preserve compatible path, symbol, run, depth, filter and seed
parameters. A URL addresses one repository and at most one file or symbol
target. Require both revisions for a comparison. Restore scoped data before
selection, and verify that the returned target matches the request. A
missing target offers the nearest valid parent without silently substituting
a different symbol.

**Back** restores the actual earlier location. **Escape** dismisses the
current layer. A run entry also offers a one-click return to its exact
originating diff. Neither a surface switch nor a hover changes run state.

### 11.3 Inspector

Lead with the name, kind, language, signature, navigable container path,
freshness and revision. Group outgoing and incoming relationships by verb,
with counts, confidence and target navigation. In the card show up to three
incident relationships, prioritizing the active route or changed edge.
For an unresolved target replace navigation with a text hint.

Follow the summary with diagnostics and spans, permitted snippets, related
work and memory, then expandable provenance and the redacted raw record.
A missing snippet or unavailable chip leaves the remaining sections usable.

### 11.4 Filters

Choose a repository, then filter by language, symbol kind, edge kind,
confidence, freshness, diagnostics, path prefix, community and change status
in Diff. Apply filters before drawing. Keep path and coverage counts in sync.
The Tests preset emphasizes test symbols and test relationships. If none are
reported, state that no test links were returned in the current scope.

## 12. Security and privacy

Enforce repository and visibility policy at the gateway before
serialization. Preserve the configured native and HTTP visibility ceilings
on memory chips. Return repository-relative paths only. Omit source excerpts
by default in hosted mode. Honor redaction on the reader, callout, accessible
list and clipboard path.

Keep the existing local trust boundary and hosted admin checks for indexing.
Graph reads never invoke arbitrary AST queries or execute repository code.
Require explicit action and applicable platform capabilities for clipboard
and local file operations.

## 13. Accessibility

Follow the same keyboard, focus, reduced-motion and fallback requirements
as Knowledge Graph. Provide a searchable structure list and a delta table
with symbol, path, status, confidence and impact distance. Announce repository,
scope, active filters, selection, comparison and coverage in text. Name
gutter controls after their destination symbol. Keep the reader reachable
without a canvas. Snippets require a path and line label.

## 14. Performance targets

Apply the [common performance targets](graph-visualization-engine.md#8-performance-and-acceptance)
and measure these code-specific cases separately.

| Case | Target |
| --- | --- |
| Neighborhood up to 500 nodes and 1,500 edges | Warm request p95 below 300 ms and interactive within 500 ms after load |
| File up to 200 symbols | Render within 500 ms after load |
| Atlas representing 50,000 symbols and 200,000 edges | First paint under 2 s with at most 2,000 displayed nodes and edges combined |
| Run outline with up to 50 touched files and warm cache | Request p95 under 2 s |
| Cold comparison with persisted base | Overlay p95 under 5 s. Render the summary independently. |
| Cached symbol selection | Reader p95 under 100 ms, with lazy related records allowed to follow |

Exercise the 500/2,000, 5,000/20,000 and 20,000/80,000 node/edge fixtures.
Record returned and displayed counts separately. A fixture aggregation
result cannot establish the live gateway's payload bound.

## 15. Integration constraints

Use the [shared qualification and rollback plan](graph-visualization-engine.md#9-integration-and-rollback).
Keep the symbol identity and source contracts stable. Test the atlas, file,
neighborhood and overlay projectors on both paint backends. Maintain
repository, run and revision checks on every asynchronous completion,
including details, related memory, indexing reports and outlines.

A lost progress event must not leave an empty repository stuck in a loading
state. Poll summaries while a known index job is pending and stop after a
terminal report or an indexed baseline is confirmed. A failed read provides
a retry without starting another job. Keep this independent of graph drawing.

## 16. Test plan

- Verify stable symbol keys across line shifts, changed record IDs on
  edits, duplicate ordinals and container chains across supported languages.
- Check bounded graph traversal, cycles, self-links, unresolved hints,
  directory aggregation, stale opt-in and explicit coverage.
- Verify schema versions, visibility, path redaction, native/HTTP parity
  and cursor reconciliation on the same fixtures.
- Compare the delta list and summary to the overlay, including skipped
  files, exact revisions, inbound and outbound confidence and retargeting.
- Check outline-based navigation with the diff dock open and collapsed.
  Return to the correct hunk with the original review state intact.
- Shell layout and input. Verify the shared rail, run dock and compact sheet,
  resizing, surface switching, back navigation and focus restoration.
- Rendering. Exercise both HTML-in-Canvas and overlay, mixed confidence,
  self-loops, reciprocal links, unresolved targets and comparison sides.
  Verify that setting a filter cannot restore pruned edges through the overlay.
- Accessibility and scale. Apply the [shared test matrix](graph-visualization-engine.md#8-performance-and-acceptance)
  and the code-specific targets in section 14.

## 17. Acceptance criteria

- Both clients use the same scene contract, camera, placement rules and
  HTML backends as Knowledge Graph. The three-mark fixture atlas labels
  all three records and states its truncation reason.
- Opening a run symbol requires at most two interactions. Back returns to
  the same task, file, hunk and active tab. Unavailable code data leaves
  the original diff and run controls usable.
- The fixture route from `graphReducer` through `codeGraphReducer` to
  `renderCodeGraphSurface` shows a syntactic reference and a heuristic call.
  Calls-only filtering eliminates the mixed route. Selection preserves both
  the edge direction and confidence stroke.
- The revision fixture shows one addition, one removal and one modification.
  The base-only symbol cannot open head source. The added call is exact.
  The list and card agree on changes, confidence and coverage.
- The user can traverse related memory and return without losing code scope.
  A late response cannot mix repositories, runs, revisions or visibility.
  A hidden record never changes the accessible counts or path suggestions.

## 18. Decisions requiring additional data

Keep full-repository search, reliable rename detection and richer type
resolution separate from rendering. Each requires producer support and
independent accuracy or latency evidence. Preserve the existing behavior for
unsupported languages and missing snippets.

## 19. References

- [Shared engine](graph-visualization-engine.md) and [screen design](graph-visualization-design.md)
- [Code Graph design research](code-graph-brainstorming-report.md)
- [Tree-sitter AST specification](opensymphony_tree_sitter_ast_spec.md)
- [Knowledge Graph contract](llm-wiki-graph-view-spec.md) and [OKF memory model](okf-memory-spec.md)
- [Desktop run operations](desktop-run-detail-operations-spec.md)
- [Multi-repository memory and code intelligence](../tasks/multi-repo-memory-server-with-code-intelligence.md)
