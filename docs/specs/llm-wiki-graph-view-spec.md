# Knowledge Graph technical specification

**Draft · 11 December 2026 · Shared desktop and web clients**

Read the [visual and interaction design](graph-visualization-design.md) alongside
this specification. It describes the screens and the five-stop fixture journey.
This document defines the proposed behavior for engineers implementing the
renderer and reviewers verifying it. [Graph View](../graph-view.md) describes
the running workbench.

## 1. Summary

Use a stable two-dimensional map of project memory. Draw geometry with Canvas
2D. Draw real HTML area buttons, labels and the selected relationship card
through HTML-in-Canvas where supported. A positioned DOM layer uses identical
elements, measurements, coordinates and interaction semantics elsewhere.

The [AI-COE publications map](https://ai-coe.trilogy.com/publications/)
provides the visual reference. Its frozen archive has 213 posts, 13 subjects,
curated relationships and six reading paths. OpenSymphony serves changing,
permission-scoped catalogs. It must preserve identity across refreshes and
distinguish recorded evidence from a suggested reading order.

## 2. Goals

- Recognize a project area by position and name across searches, drill-downs,
  time changes and live updates.
- Trace a capsule to its supporting work, links, citations and code. Make
  every relationship inspectable in both directions.
- Preserve the [Open Knowledge Format](okf-memory-spec.md) model, accessible
  search, deep links, keyboard operation and native/HTTP parity.
- Bound scene work by what a person can read and interact with in the viewport.

## 3. Boundaries

Knowledge Graph and [Code Graph](code-graph-view-spec.md) use the
[shared visualization engine](graph-visualization-engine.md). Each owns
its query contract, identity, filters and reader content. Task Graph keeps
its scheduling view and run inspector.

Keep graphical operations read-only. The orchestrator owns scheduling. Use
gateway data and existing application commands for navigation. Graph
browsing needs no agent calls, local filesystem scans, new credentials,
external fonts or remote graph service. Preserve the CLI and default Cargo
installation.

## 4. Users and workflows

| Entry | Result | Return target |
| --- | --- | --- |
| Operator opens Knowledge Graph | Atlas, available paths and scoped diagnostics | Previous graph surface |
| Maintainer opens a completed task capsule | Selected concept, incident relationships and summary | Same task page, row and query |
| Reviewer follows a path | Numbered stops with evidence for each hop | Prior filters, date, camera and rail scroll |
| Developer follows a symbol source | Code Graph at the referenced repository and symbol, or explicitly labeled file fallback | Exact capsule and source row |

## 5. Product shape

The window contains a compact shell, one rail and one map. The rail switches
among discovery, results, an ordered path and the reader. The selected concept
also gets a bounded in-scene card. Reserve its footprint before placing other
labels. Compact layouts use the reader sheet for these details.

Keep the public graph modes. Each uses the same stable coordinates for a given
level of detail. Modes express navigation intent, independently of the camera.

| Mode | Behavior |
| --- | --- |
| Atlas | Named groups and their strongest visible connections within the selected bundle. Bundle selection switches the data scope. |
| Bundle | Browse directory containment in the rail. Highlight members on the map. |
| Community | Match every membership, including secondary ones. Keep surrounding areas dim for orientation. |
| Neighborhood | Explicitly expand one or two hops from the selected concept using chosen link families. Highlight off-group destinations. |
| Timeline | Expose the cumulative UTC date control, available with the other views. |
| Evidence | Prioritize source, citation and resource records and show incoming and outgoing links. |

Track the active path, search, date cutoff and selection independently.
Changing the primary mode preserves compatible filters. A deep link outside
the current filter opens a separate navigation entry, preserving the earlier
view for Back.

## 6. Graph model

### 6.1 Nodes

| Kind | Description |
| --- | --- |
| `bundle` | OKF bundle root. |
| `directory` | Directory grouping inside a bundle. |
| `concept` | Any OKF concept document. |
| `tag` | Tag synthesized from frontmatter. |
| `resource` | Canonical resource URI when present. |
| `citation` | External URL or mirrored reference concept. |
| `source_ref` | Linear issue, GitHub PR, merge SHA, source snapshot, or similar support. |
| `community` | Detected graph community, used as an overlay or virtual node. |

Concept fields include the following when available. Preserve unknown types and optional fields.

- bundle ID
- concept ID
- type
- title
- description
- path display
- resource
- tags
- timestamp
- visibility
- freshness
- warning count
- frontmatter summary
- unknown frontmatter fields
- body preview
- metrics such as indegree, outdegree, degree, centrality, bridge score and community ID

### 6.2 Edges

| Kind | Direction | Source |
| --- | --- | --- |
| `contains` | parent to child | Bundle and directory hierarchy. |
| `markdown_link` | source concept to target concept | Standard Markdown links. |
| `external_link` | concept to URL | External Markdown links. |
| `cites` | concept to citation or reference | Citations section and source refs. |
| `tagged_with` | concept to tag | Frontmatter tags. |
| `describes_resource` | concept to resource | Frontmatter resource URI. |
| `scoped_to` | concept to work graph node | OpenSymphony scope refs. |
| `source_supported_by` | concept to source ref | OpenSymphony source refs. |
| `same_resource` | concept to concept | Shared canonical resource, symmetric despite storage order. |
| `depends_on`, `reported` | task to predecessor, task to claim revision | Tracker dependency and recorded engineering finding. |
| `supported_by`, `specified_by`, `applies_to` | claim revision to evidence, test or symbol version | Verified typed path with source revision and locator. |
| `supersedes`, `contradicts` | claim revision to claim revision | Recorded replacement or cited conflict. |

Use “links to” for `markdown_link`. Reserve “blocks”, “depends on” and other causal verbs for explicitly typed, evidenced records. Keep unknown edge kinds in diagnostics with a generic label and no assumed direction.

Report unresolved links from the accessible source before pruning missing graph endpoints. Never create a navigable target or expose a hidden record to explain one.

## 7. Data contracts

The client should not parse private files directly during normal operation. It should consume versioned DTOs from the gateway or memory server.

### 7.1 Bundle list

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "bundles": [
    {
      "id": "local-default",
      "title": "OpenSymphony Memory",
      "okf_version": "0.1",
      "visibility": "private",
      "concept_count": 412,
      "updated_at": "2026-06-13T17:00:00Z"
    }
  ]
}
```

### 7.2 Graph snapshot

Empty collections illustrate the envelope. Populated snapshots use the
node, edge and membership contracts in section 6.

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "bundle_id": "local-default",
  "cursor": {"sequence": 1842, "partition": "memory-graph:local-default"},
  "nodes": [],
  "edges": [],
  "communities": [],
  "filters_applied": [],
  "generated_at": "2026-06-13T17:00:00Z"
}
```

### 7.3 Concept detail

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "bundle_id": "local-default",
  "concept_id": "issues/COE-123",
  "frontmatter_view": {
    "primary": {},
    "opensymphony": {},
    "unknown": {}
  },
  "body_markdown": "# COE-123",
  "links": [],
  "citations": [],
  "source_refs": []
}
```

### 7.4 Gateway reads and updates

- `GET /api/v1/memory/bundles`
- `GET /api/v1/memory/bundles/{bundle_id}/graph`
- `GET /api/v1/memory/bundles/{bundle_id}/concepts/{concept_id}`
- `GET /api/v1/memory/bundles/{bundle_id}/communities`
- `GET /api/v1/memory/search?query=...`
- event stream kind `memory_graph_updated`

All memory graph responses are versioned with `schema_version`. The initial
local bundle ID is `local-default`. Hosted adapters may expose additional bundle
IDs later without changing the DTO shape.

Read endpoints accept `visibility=public` to return only public concepts, or
`visibility=all_accessible` to make the default local-accessible scope explicit.
The default local loopback mode returns concepts accessible to the local process.
`visibility=private` is rejected. Hosted
gateway adapters must resolve credentials to an equivalent accessible scope
before calling the DTO boundary. DTOs must not expose absolute local paths or
`.opensymphony/memory/` paths. Concept path fields are bundle-relative display
paths only, and body/snippet fields are redacted at the server boundary.

Search binds the caller's granted scope before applying query, visibility,
bundle, community, area, project and result limits. Return scope, graph
generation and coverage with the results.

`memory_graph_updated` uses the gateway event journal envelope and carries this
payload:

```json
{
  "schema_version": {"major": 1, "minor": 0, "patch": 0},
  "bundle_id": "local-default",
  "cursor": {"sequence": 1843, "partition": "memory-graph:local-default"},
  "updated_at": "2026-06-13T17:01:00Z"
}
```

Treat `memory_graph_updated` as invalidation. Keep the event journal replay
cursor separate from the graph snapshot cursor. Neither is a content hash.
A read can advance the snapshot cursor without changing a single record.
Retain periodic reconciliation if event delivery fails. Compare sequences
only within a partition. The current Rust sequence can exceed JavaScript's
safe integer range. Coalesce uncertain comparisons into a fresh scoped read,
using a local request generation to reject late responses. Use a lossless
representation if exact cross-language ordering is required.

### 7.5 Graph projection

The first usable map must work from `MemoryGraphSnapshot` and lazy
`MemoryConceptDetail`. Use the same `GraphDataAdapter` for fixtures, gateway
HTTP and Tauri commands. Preserve the native camelCase request arguments.
Do not depend on an additional query per node.

The [LadybugDB memory service](ladybug-memory-architecture.md) supplies
the scoped records for the next major release. Include graph generation,
claim revision, evidence locators and path coverage in the versioned contract.
The desktop and web clients share the same set of predicates.

| Data | Display behavior | Producer responsibility |
| --- | --- | --- |
| Community member IDs | Full membership list and area filters | Explicit visual home plus a reason per assignment |
| Directed edges, citations and source references | Typed display verbs, source links and reverse index | Verified predicate with a specific passage or revision locator |
| Node timestamp | Cumulative known-date filter | Separate created, updated and captured times |
| Node and edge IDs | Compare visible data and derive layout inputs | Stable bundle content version and per-concept detail version |
| Snapshot links | Deterministic paths between chosen endpoints | Editorial question and ordered, evidence-backed stops |

Test the contract in Rust and TypeScript. Label missing evidence and unknown
dates explicitly. A client must never infer passage text or chronological
lineage from ordinary adjacency.

Use structured keys internally. Concept identity is the bundle plus the exact
concept ID. A community uses its exact community-list ID. Keep render node
IDs and navigable IDs in separate fields. The gateway may emit a graph node
prefixed with `community:` and the community list may itself carry a prefixed
ID. Resolve against the list explicitly. Never strip a prefix from an
arbitrary aggregate ID.

A PR needs provider, canonical repository and PR number. A symbol needs
repository and symbol key. Scope a citation ID to its owning concept unless
the producer guarantees wider uniqueness. The gateway projection must
disambiguate such entities before merging rows. When only ambiguous legacy
IDs are available, retain the source on its own capsule and suppress any
unverified shared diamond or route.

## 8. Rendering architecture

Use the [common projection, layout, Canvas 2D and HTML-in-Canvas contracts](graph-visualization-engine.md).
The knowledge projector retains the original `MemoryGraphNode` and edge keys.
Resolve area buttons from the membership index. Treat bundle and directory
nodes as navigation and structural context. Coalesce a community graph record
and its matching button into one addressable control. Never draw a duplicate
isolated dot for the same community.

Use the cluster preset for the atlas. Concept radius starts at 4 CSS pixels
at reference zoom and grows with the square root of distinct direct concept
neighbors, capped at 12. Count only resolved, direct concept links and
citations to concepts. Exclude hierarchy, tags, resource fan-out and reading
order. Label the measure in the key. Reuse the full authorized layout across
user filters. At low zoom aggregate tightly packed marks, and expand on demand.

## 9. Layout and community membership

Assign one visual home per concept and retain the full membership set. The
server's community list defines membership. A layout decision has no effect on
capture, retrieval, documentation routing or the stored capsule.

1. Prefer an explicitly identified primary area when it belongs to the
   authorized membership set. Treat an ordinary `metrics.community_id` as a
   hint. A projection that collects multiple sorted entries into one map
   slot can pick a group solely by string order.
2. If a record has one membership, use it. Otherwise rank candidate areas by
   independent evidence, starting with explicit area labels and supported
   repository associations, then direct neighbors in that area. Downweight
   areas that cover most of the bundle. A shared milestone alone contributes
   no placement weight. Preserve a still-valid previous home on equal scores,
   then break ties deterministically by stable record and group key.
3. For a cold start with only weak signals, mark the chosen location as a
   layout grouping. Offer **Why here?** with its basis. Keep records without
   any usable group in an unclassified region. Never infer a domain relation
   from distance. Show at most two secondary links per concept at rest.
4. Rank shared sources, resources and tags by distinct participants. Keep
   only unambiguous entities with at least two participating concepts as
   overview diamonds. Let users inspect singular evidence in the reader.
   Keep important rare areas discoverable through search and the full list.

For aggregation, derive the displayed representatives from matching members
and keep their true IDs. An area-filtered graph need not contain a bundle
node. Retain the root in navigation metadata. Count links between groups from
distinct source edges. Expand the selected group using its original members.
Never look up a removed concept to position an aggregate label.

## 10. Interaction requirements

Use the [shared input and navigation model](graph-visualization-engine.md#6-interaction-and-navigation).
Keep selection separate from preview and neighborhood focus. A keyboard focus
event must never execute `NODE_FOCUSED` or add a committed selection.

### Search and counts

Use snapshot labels, identifiers, tags and safe source metadata for immediate
matching. Tokenize case-insensitively, require every query token and rank
exact identifiers ahead of titles and secondary fields. Name the matched
field. Apply all active facet families together. Within a facet accept any
selected value, except explicit two-area comparison, which requires both.
Exclude unresolved edges from traversal while keeping their warnings visible.

Distinguish filtered concept totals, visible scene marks and whole-bundle
diagnostics. Recompute stale counts and warning sums from matching concepts.
A gateway search result outside the loaded bundle appears separately with
its scope. Never present a filtered subset of a limited global response as
an exhaustive scoped result.

### Reading paths

A path has a stable key, question, ordered concept IDs and a basis. Distinguish
an authored reading order from a computed link path. In the fixture, give
the [five-stop example](graph-visualization-design.md#knowledge-graph-walkthrough)
an explicit ordered definition beside the existing fixture. In live data,
offer authored questions only if supplied by an authorized producer. Otherwise
offer **Trace to…** between two chosen concepts.

For paths beyond loaded records, request a scoped path from the graph
service. Show each verified predicate, its direction and its evidence.
Within a loaded view search resolved directed links and citations with bounded
breadth-first traversal, stable-ID tie breaks and at most six hops. Exclude
shared tags, membership, containment, unresolved targets and co-occurrence.
Offer reverse traversal explicitly and show the stored direction. State
“No path in this view” if the filtered, bounded search finds none. Never
join across filtered or missing stops. Leave an incomplete route navigable
only in its supported segments, and provide a clear route reset.

### Time and history

Bucket valid node timestamps in UTC months, including empty intervals.
Apply repository and other facets before computing the histogram. For a
cutoff, include records strictly before the next month starts. Exclude
undated records from playback and show their count with an explicit option
to include them. Disable Play with fewer than two occupied intervals. Pause
on navigation. Clear a selection excluded by a new cutoff and announce it.
Latest restores the full dated and undated set. Recompute visible counts
and incident links at each step without rerunning layout.

Keep the strict `opensymphony://memory/` bundle, community and concept URL
formats. Pass a bare community ID directly from the resolved membership
record. Concept IDs preserve internal path segments. Additional session
history belongs to the app. Do not append query or fragment state to these
URLs. Opening an unavailable target reports that outcome without falling back
to an unrelated node.

## 11. Reader and relationship card

Use the [reader design](graph-visualization-design.md#knowledge-graph-walkthrough).
Show summary, freshness, available source, original Markdown, links, citations
and provider references. Keep producer metadata and unknown frontmatter in
expandable sections. A raw view represents the permitted fields, never
unsanitized original YAML. Render the body with the existing allowlist.

Use the snapshot's directed edges to distinguish incoming and outgoing links.
Detail arrays can lack direction. Show an undirected “Related” row when
direction cannot be established. Use the source's recorded predicate when
supported, otherwise the edge-kind verb. Show at most three distinct rows on
the card, prioritizing the active step, direct citations and source support,
then other explicit links. Deduplicate by source, predicate, target and
locator. Keep the entire set available in the rail.

Open a code symbol only with unambiguous repository and symbol identity.
A validated repository-relative file reference opens File instead. Show
ambiguous, missing or stale destinations as such. Never present file
co-occurrence as proof that a symbol changed.

## 12. Security and privacy

Filter inaccessible nodes, counts, source links, communities and route
suggestions at the gateway before projection. Apply the shared scope-reset
rules to cached details and background results. Keep unknown frontmatter
subject to redaction. Clipboard, external links and local file actions need
explicit user input and the applicable platform capability.

## 13. Accessibility

Provide a searchable semantic list for every visible kind, with a separate
ordered list for path stops. Keep all results reachable with paging or
accessible virtualization. Announce the current bundle, active query, matching
count, selected item and diagnostic summary. Provide keyboard actions for
area selection, date stepping and relationship traversal. Support reduced
motion and the [shared fallback behavior](graph-visualization-engine.md).

## 14. Performance targets

Use the shared 500 ms post-load and 100 ms cached selection targets. At
5,000 concepts aggregate by viewport density and cap labels even when a
hub is hovered. At 20,000 start with named, expandable groups. Distinguish
client-side aggregation from transport cost. A bounded gateway response
needs explicit coverage metadata before the client can claim full counts.

## 15. Integration constraints

Reuse fixture, HTTP and Tauri adapters. Keep event-triggered invalidation
and reconciliation. Avoid refetching every open capsule on an unchanged
snapshot. Use the committed graph generation, policy epoch and detail version
to detect changes. A body edit must advance the affected detail version.
Preserve scroll and loaded content during same-scope refresh.

## 16. Test plan

Run the [shared engine checks](graph-visualization-engine.md#8-performance-and-acceptance).
Extend the existing visualization fixture with dated records, undated
records, multiple sources, unresolved links and high-overlap areas. Keep
the baseline case unchanged. Verify the list and graph agree at each step.
Check URL round trips for both `area:code-intelligence` and `community:1`.
Test identical node IDs with renamed titles, new memberships, delayed detail
responses and changed permissions.

## 17. Acceptance criteria

- The standard workbench has 74 concepts and seven area controls. Selecting
  Code Intelligence yields 16 members, one stale concept and one warning.
  Concept names appear immediately. Counts stay correct on the list and map.
- The fixture route retains five numbered stops. Selecting stop 4 shows
  one outgoing and two incoming Markdown links with the correct direction.
  The source at stop 2 opens from the reader. Back restores the prior path.
- At overview scale, a concept-only filter works without a visible bundle
  node. Each aggregate has an accessible name, count and expansion action.
- A same-scope refresh cannot reset a panned camera or lose reader scroll.
  A late result from an old profile cannot repaint the view.
- All checks run against native drawable and overlay modes. The user can
  complete the path using only keyboard controls and the list.

## 18. Decisions requiring additional data

Editorial paths, passage-level predicates and exact body-version
invalidation require producer data beyond the minimal graph snapshot.
Keep them independently discoverable by capability. The core visualization
can ship with typed links, scoped exploration and explicit endpoint tracing.
