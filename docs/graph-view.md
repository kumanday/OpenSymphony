---
type: topic-doc
area: graph-view
visibility: public
last_memory_sync: 2026-07-02T03:46:15.373470+00:00
---

# Graph View

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Current model

- COE-461 contributed: PR #164: Expose memory graph DTOs and endpoints (merge `762cec5`)
- COE-464 contributed: PR #165: Derive OKF memory graph metrics and communities (merge `7d58035`)
- COE-465 contributed: PR #166: Add shared frontend graph package (merge `21281d0`)
- COE-467 contributed: PR #171: Add Knowledge Graph renderer (merge `1337903`)
- COE-468 contributed: PR #169: Add Knowledge Graph inspector surface (merge `960541a`)
- COE-469 contributed: PR #170: Wire live memory graph privacy gates (merge `11ac876`)

## Important invariants

- Preserve the behavior described in the recent captured changes unless current code and tests show it has changed.
- Use capsule source refs to inspect the original PR or Linear issue when context is ambiguous.

## Operational flow

- No generated diagram requested for this sync.

## Known gotchas

- No area-specific gotchas were inferred from the selected memory.

## Recent changes

- COE-461: Memory Graph DTOs And Gateway Endpoints
- COE-464: Graph Extraction, Metrics, And Community Pipeline
- COE-465: Shared Graph Frontend Package And Reducers
- COE-467: Three.js Graph Renderer And Worker Layouts
- COE-468: Concept Inspector, Search, Filters, And Accessibility Fallback
- COE-469: Live Memory Graph Integration And Privacy Gates
- COE-471: Graph Scale, Visual Regression, And Web/Desktop Hardening
- COE-498: Tree-sitter Provider Skeleton And Rust Parsing
- COE-499: Memory Context AST Provider Integration
- COE-500: Query Packs For Supported Agent Languages
- COE-501: Code Intelligence Persistence And Ingestion
- COE-502: Read-Only AST MCP And CLI Tools
- COE-503: Code Intelligence Performance Docs And Hardening
- COE-506: Invert CodeIntelIndex trait ownership after AST memory integration
- COE-507: Deduplicate query-pack assets for grammar variants
- COE-508: Cache code-intel parsers and compiled query packs
- COE-520: Route desktop Knowledge Graph through native gateway commands
- COE-521: Workflow Target Branch Model And Init Customization
- COE-522: Init Target Branch Prompt And Flag
- COE-523: Update Workflow Settings Mode
- COE-524: Template Docs And Settings Hardening
- COE-525: Desktop Installer Contract And Release Metadata
- COE-526: Desktop Release Bundle Pipeline
- COE-527: Source Build Fallback And Prerequisites
- COE-528: App Download Install And Launch Flow
- COE-529: Desktop Auto-Update Flow
- COE-530: Installer Docs And End-To-End Validation
- COE-531: Workspace Shell Graph Hero And Surface State
- COE-532: Symbol Identity Container Chain And Code Read Model
- COE-533: Code Graph DTOs Gateway Routes And Native Commands
- COE-534: Code Graph Frontend Surface Adapters And Inspector
- COE-535: Run Diff Symbol Navigation And Code Overlay
- COE-536: Cross Graph Code Memory And Work Chips
- COE-537: Code Graph Scale Accessibility And Parity Hardening
- COE-540: Canonical Codex Thread Reuse And Workspace Retention
- COE-541: Durable Codex Thread Archive And Debug Recovery
- COE-542: Target Branch Code Index And Revision Snapshots
- COE-543: Workspace Code Overlay And Composite Graph
- COE-544: Indexed Agent Code Context And Retrieval
- COE-545: Edge Delta And Module Topology Diff
- COE-546: Code Graph Bootstrap UX And End-To-End Validation
- COE-547: Central Multi-Repository Config And Safe Migration
- COE-548: Canonical Repository Binding And Task Propagation
- COE-549: Verified Checkouts Instructions And Harness Envelopes
- COE-550: Per-Instance Memory Catalog And Source Migration
- COE-551: Scoped Cross-Repository Memory And Leaf Overlays
- COE-552: Private work item
- COE-553: Parent Execution Roots And Child Workspace Reuse
- COE-554: Restart-Safe Parent Integration Controller
- COE-555: Parent Repair Review And Merge Lifecycle
- COE-556: Bottom-Up Subtree Cleanup And Recovery
- COE-557: Private work item
- COE-562: Implement artifact validation and digest primitives
- COE-563: Implement task-packet admission and freeze tooling
- COE-564: Implement verifier execution and outcome records
- COE-565: Implement isolated workspace materialization
- COE-566: Implement configurable run matrices and scheduling
- COE-567: Implement run lifecycle and process-protocol primitives
- COE-608: ACP Profiles And Executable Protocol Client
- COE-609: ACP Session Ownership And Durable Recovery
- COE-610: ACP Client Callbacks And Session Configuration
- COE-611: ACP Execution Routing And Worker Integration
- COE-612: ACP Operator Requests And Response Routing
- COE-613: ACP Extensions And Harness Operations
- COE-615: ACP Runtime Conformance And Live Qualification
- PR-196: Desktop task and diff latency plus live-refresh UX fixes
- PR-197: Graph visualization command center and shared fixtures

## Source refs

- COE-461
- COE-464
- COE-465
- COE-467
- COE-468
- COE-469
- COE-471
- COE-498
- COE-499
- COE-500
- COE-501
- COE-502
- COE-503
- COE-506
- COE-507
- COE-508
- COE-520
- COE-521
- COE-522
- COE-523
- COE-524
- COE-525
- COE-526
- COE-527
- COE-528
- COE-529
- COE-530
- COE-531
- COE-532
- COE-533
- COE-534
- COE-535
- COE-536
- COE-537
- COE-540
- COE-541
- COE-542
- COE-543
- COE-544
- COE-545
- COE-546
- COE-547
- COE-548
- COE-549
- COE-550
- COE-551
- COE-552
- COE-553
- COE-554
- COE-555
- COE-556
- COE-557
- COE-562
- COE-563
- COE-564
- COE-565
- COE-566
- COE-567
- COE-608
- COE-609
- COE-610
- COE-611
- COE-612
- COE-613
- COE-615
- PR-196
- PR-197

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
## Graph visualization workbench

The [interaction design](specs/graph-visualization-design.md) and
[rendering contract](specs/graph-visualization-engine.md) describe the target.
The [upgrade guide](graph-upgrade.md) lists outstanding qualification work.

Graph rendering work needs dense, stable data long before a live daemon has
any. The workbench provides that as code, so every iteration, screenshot, and
test sees the same graph:

- `packages/graph/src/viz-fixture.ts` — deterministic knowledge-graph
  snapshot (~100 nodes, 7 `area:*` communities, concepts that belong to more
  than one area, mixed node kinds and degrees) built from a seeded PRNG.
- `packages/api-client/src/graph-viz-demo.ts` — matching task-graph demo
  (`graphVizDemoTaskGraph`) whose dependency shapes stress the arrow
  routing: several skip-level dependencies fanning out from one blocker plus
  overlapping skips from different blockers, and a backlog tier (VIZ-114…120)
  with cross-pane blockers and multi-hop chains that exercise ancestry
  critical-path highlighting. `createGraphVizDemoTransport()` wraps it all in
  a `MockGatewayTransport`.
- `graphVizFixtureCompletedTasks` (in `viz-fixture.ts`) — 31 completed tasks
  with PR evidence (including abandoned unmerged PRs) whose capsule ids
  resolve to real fixture concepts, feeding the Completed pane's table,
  search, sorting, and pagination in the workbench.

### Running the workbench

```bash
npm run dev --workspace @opensymphony/desktop
# then open http://127.0.0.1:1420/?fixtures
```

`?fixtures` mounts the desktop shell on the demo transport and fixture graph
adapter instead of the local gateway (see `apps/desktop/src/index.ts`).
Packaged Tauri builds never carry a query string, so production behavior is
unchanged.

Knowledge Graph repaints its canvas when the system switches between light
and dark mode. Code Graph keeps a dark canvas in both modes. For website
screenshots, open `?fixtures` in a 1440 × 940 viewport with dark mode and
reduced motion enabled. Wait for `canvas[data-nonblank=true]` and the area
labels to appear before capturing the full page.

### Renderer architecture

Both maps use Canvas 2D. `packages/ui-core/src/knowledge-graph-scene.ts`
projects the layout, calculates community outlines and resolves hits. Keep
the Three.js projection parity test. Three.js is a test dependency.

`graph-html.ts` owns the buttons used for labels. It uses native drawable
children with `requestPaint` and `drawElementImage` when available. On a
webview without those methods it positions the same controls on a sibling
layer. Use `?fixtures&nohic` to force that path. Inspect `data-backend` on
the canvas to see which path is active.

Drag to pan, use the wheel or + and − controls to zoom, and use Fit to
reframe. Search within the current view. Arrow keys move focus in the list,
Enter selects and Shift + Enter explores the neighborhood. Use the arrows
in the map header to return across surfaces. Changing profiles clears history.

Select **Trace connections from here**, then select a second record. The
reader follows resolved links in the current projection for up to six hops,
1,000 records and 20,000 edges. Each step shows the direction and any reported
confidence. Structural folders, area groups and tags cannot bridge two records.
A truncated search reports its limit. Use the separate task, symbol and
capsule links to cross views.

Task-graph dependency arrows distinguish depth by where and how they meet the
target's connector circle: next-level edges arrive vertically at the **top** of
the circle (arrowhead pointing down), while skip-level edges route through a
left gutter — one lane and one hue per blocker, rounded corners, colored
arrowheads — and arrive horizontally at the **left** edge of the circle
(arrowhead pointing right). Hovering a task spotlights its incident arrows. See
`renderTaskGraphLink`/`buildTaskGraphLinks` in
`packages/ui-core/src/app-shell.ts`.

Read-only task cards are a single row: the connector circle, the identifier and
title, then the run **Status** pill and a **BLOCKER** badge (when the task is
actively blocking others) pinned to the right. Dependencies read from the
arrows and the connector glyph (`<`, `>`, `<>`), not a text line; the full
`blocked by … | blocks …` breakdown lives in the Run Detail panel. The task
filters are **Status** and **Search** only — every node is a task, so there is
no kind or runtime filter.

### Three-pane task graph

The desktop task surface splits into three panes
(`renderTaskGraphPanes` in `packages/ui-core/src/app-shell.ts`):

- **Completed** (collapsible, left) — a searchable, sortable, paginated
  table served by `GET /api/v1/memory/completed-tasks`. Rows come from the
  memory server's LadybugDB catalog first (issue capsules with their
  normalized `pull_requests` evidence — completed tasks survive Linear
  archival and the Linear API is never queried on this path), merged with
  orchestrator-known completions not yet captured (`source:
  "orchestrator"`). Each row lists all of its PRs — the newest bold,
  unmerged ones struck through — plus a memory-capsule button that opens
  the task's capsule through `openMemoryDeepLink`.
- **Current** (center, never collapses) — the dispatchable dependency graph
  as before (Todo / In Progress / Human Review / Rework). Canceled nodes
  also stay here (they have no other pane, and the Canceled status filter
  must still surface them). Selecting or hovering a task boldens its
  incoming and outgoing edges, including outgoing edges that leave the
  pane's right side toward blocked Backlog tasks.
- **Backlog** (collapsible, right) — backlog-state Linear issues, now
  included in the task-graph snapshot (`LinearClient::project_task_graph_issues`
  returns them from the same single project scan that already served the
  identifier lookup; the scan also carries unrequested *active*-state issues,
  so a task promoted Backlog→Todo appears in Current even before the
  orchestrator control plane tracks it). Cards use the Current pane's grammar with faded
  edges; hovering or selecting a backlog task boldens its full **ancestry
  critical path** — every unfinished upstream chain that must complete to
  unblock it — across both panes, and dims unrelated backlog cards.

Cross-pane edges live in a measured SVG overlay
(`positionTaskGraphCrossLinks`): paths carry the same
`data-link-from`/`data-link-to` contract as in-pane edges and are
repositioned on scroll, resize, and collapse; endpoints scrolled out of
their pane hide instead of drawing across headers.

**Live status reflection.** The Current and Backlog panes are pure
functions of the latest task-graph snapshot — `renderTaskGraphPanes`
re-partitions the fresh nodes on every render — so a status change moves a
task between panes on the next live refresh with no restart: Backlog→Todo
lands it in Current, Todo→Backlog returns it, and a completion drops it from
Current. The Completed pane loads separately, so `refreshLiveGatewayData`
reloads it whenever `completedTasksSignature` changes — a signature over
both the task graph's done nodes and the dashboard snapshot's control-plane
completed count, so completions surface even when the finished issue is
absent from the task graph (e.g. no project metadata). `memory_graph_updated`
events reload it too, for capsule/PR evidence captured after completion.
Only real completions count: a workspace recovered at daemon startup whose
issue sits in a non-active tracker state is *parked* (runtime `idle`, and
the tracker state decides its pane), never reported as `completed`, and the
scheduler's 60-second dispatch discovery reopens a parked issue as soon as
its tracker state turns active again — no orchestrator restart required.

### Drill-down navigation

The knowledge graph navigates through three levels, mirroring the Obsidian
LLM-wiki experience (areas → concepts/tags → issue capsules) and back out:

- **Atlas → area**: a stationary click on an area cloud (while zoomed out
  enough that its title is visible) drills into that community — the view
  re-lays out around only its members (`COMMUNITY_SELECTED` + community
  filter). Dragging on the same cloud still pans.
- **Area → capsule**: selecting a concept lazily fetches its memory capsule
  through `GraphDataAdapter.getConceptDetail` and renders it in the
  inspector: frontmatter chips, the markdown body
  (`packages/ui-core/src/memory-markdown.ts`, escaped-first allowlist
  renderer), linked concepts, citations, and source refs. Capsule links
  (including `[[wiki-links]]` in the body) navigate the graph to their
  target node, re-drilling across areas when needed. The clickable entity
  list and the inspector live in the resizable lower workspace columns
  (narrow list left, capsule right), so the graph stage, the entities, and
  the capsule content share the fold.
- **Back out**: a breadcrumb (`Atlas › area › concept`) pops individual
  levels, Escape steps back one level at a time, and the "Show full graph"
  button still jumps straight home.

### Memory deep links

`packages/graph/src/deep-link.ts` defines the stable address format for
memory locations, designed to be embedded outside the graph UI (task-graph
artifacts, notifications, docs):

```
opensymphony://memory/<bundleId>
opensymphony://memory/<bundleId>/communities/<communityId>
opensymphony://memory/<bundleId>/concepts/<conceptId>   # conceptId keeps its slashes: issues/COE-399
```

`formatMemoryDeepLink`/`parseMemoryDeepLink` round-trip these strictly
(unknown shapes are rejected, never guessed). The app shell exposes
`OpenSymphonyAppHandle.openMemoryDeepLink(url)` — it switches to the
Knowledge Graph pane, loads the bundle, drills into the concept's area, and
opens its capsule; this is the wiring point for task-graph artifact links.
The inspector's "Copy deep link" button emits the same links. For manual
testing, `?memory=<deep-link>` on the desktop dev server (composable with
`?fixtures`) opens a link at boot, e.g.
`?fixtures&memory=opensymphony://memory/viz-workbench/concepts/concepts/code-intelligence-01`.

### Code Graph surface

Code Graph is a third shared surface in the graph toolbar. It uses the same
scene, layout adapter, camera, hulls, label LOD, hover emphasis, and
HTML controls as Knowledge Graph. `packages/graph/src/code-graph.ts` only adapts
the code DTOs and state. Atlas requests are directory/community aggregates,
while File, Neighborhood, and Diff are scoped requests. The fixture adapter
in `viz-fixture.ts`, HTTP adapter, and Tauri-native adapter all consume the
same gateway-schema DTOs.

The Code Graph filter panel covers repository, language, symbol kind, edge
kind, confidence, freshness, diagnostics, path prefix, community, and delta
status. Confidence is rendered through line style and opacity; freshness is
rendered through node opacity, border style, and an inspector badge. The
lower workspace columns provide a structure-list fallback and symbol/file
inspector with provenance, diagnostics, relationships, and a raw-record
toggle.

Code navigation follows `Repo › module › file › symbol`: stationary aggregate
clicks drill in, breadcrumbs and Escape pop one level, and double-click frames
a symbol neighborhood. Code links are strict and round-trip through:

```
opensymphony://code/<repoId>/atlas
opensymphony://code/<repoId>/files/<path>
opensymphony://code/<repoId>/symbols/<symbolKey>
opensymphony://code/<repoId>/diff/<baseRevision>/<headRevision>
```

`OpenSymphonyAppHandle.openCodeDeepLink(url)` restores mode, target, filters,
depth, revisions, and layout seed. The desktop and web boot paths accept
`?code=<deep-link>` alongside `?fixtures`; `code_graph_updated` refreshes the
active snapshot without clearing camera, drag overrides, or selection.

Code Graph hardening uses the same fixture workbench for web and desktop. The
scale tiers are edge-heavy (500/2K, 5K/20K, and 20K/80K nodes/edges), while the
reference Atlas fixture represents 50K symbols and 200K edges through at most
2,000 total node-and-edge render elements (1,000 directory nodes and their
contained edges). Atlas never renders raw symbols;
expansion is a scoped follow-up request. When a bound trims a response, the
toolbar and screen-reader summary expose both dropped counts and the reason.

The structure list is always available as the keyboard and screen-reader
fallback for Atlas, File, Neighborhood, and Diff. Freshness, confidence,
diagnostics, and diff status have text, badges, opacity, borders, or line
styles in addition to color. Reduced motion settles the shared camera
immediately. Desktop native commands use the same camelCase request names and
gateway-schema DTOs as HTTP, including the hosted default-deny snippet policy;
paths exposed to clients remain workspace-relative and stale/unsupported
records stay visible only when explicitly requested.

When the configured repository has no indexed rows, the surface lists it as an
empty target instead of showing a dead-end placeholder. `Index repository`
starts the target-branch job; accepted/progress reports update the accessible
status and coverage counts, failed or unavailable reports show diagnostics and
enable `Retry indexing`, and the completed `code_graph_updated` event refreshes
the graph. While an accepted/progress job has no event delivery, the shell
polls repository summaries and promotes an observed indexed baseline so the
surface cannot remain stuck on the empty state. The provenance strip identifies
the target revision and labels the current view as baseline, workspace-composed,
stale, truncated, or partially covered. Web uses the production HTTP adapter
and packaged Tauri uses the production native command; `?fixtures` remains a
deterministic workbench only.

### Tests that gate this area

- `packages/ui-core/__tests__/knowledge-graph-scene.test.ts` — projector ↔
  THREE parity, camera ops, hulls (incl. multi-area and outlier trimming),
  label LOD, hover emphasis, hit-tests, fixture density/determinism.
- `packages/ui-core/__tests__/app-shell.test.ts` — surface markup, LOD label
  budget through the real mount, arrow routing shape (`os-tg-hue-*`,
  rounded gutter paths), Canvas 2D pixel and navigation tests in Playwright, plus the
  drill-down flows: area-cloud click drilling, capsule fetch/render/retry,
  capsule-link navigation, breadcrumbs, stepwise Escape, and
  `openMemoryDeepLink` end to end.
- `packages/graph/__tests__/deep-link.test.ts` — deep-link round-trips and
  strict rejection, node addressing, fixture capsule determinism and link
  resolvability.
- `packages/graph/__tests__/code-graph.test.ts` and
  `packages/ui-core/__tests__/code-graph.test.ts` — code adapters, filters,
  deep links, DTO-to-scene styling, inspector markup, and layout semantics.
- `packages/graph/__tests__/deep-link.test.ts` — code deep-link round-trips and
  strict rejection beside the memory deep-link suite.
- `packages/ui-core/__tests__/memory-markdown.test.ts` — capsule markdown
  allowlist rendering and escaping.
- `packages/graph/__tests__/completed-tasks.test.ts` — completed-task
  paging/sorting/search (`pageCompletedTasks`, the fixture adapter's twin of
  the gateway endpoint) and fixture-row determinism.
- The three-pane suite inside `app-shell.test.ts` — pane rendering,
  Completed search/sort/pagination, PR emphasis, capsule deep links,
  ancestry critical-path emphasis, and pane collapse.
- Rust: `crates/opensymphony-gateway/tests/gateway.rs`
  (`gateway_task_graph_includes_backlog_issues_with_cross_edges`,
  `gateway_serves_memory_completed_tasks`),
  `crates/opensymphony-linear/tests/linear_client.rs`
  (`project_task_graph_issues_return_requested_backlog_and_active_from_one_scan`),
  and the memory crate's PR-evidence projection unit test.

When iterating on visuals, extend these fixtures and tests rather than
creating throwaway data; `AGENTS.md` ("UI separation") points here.
