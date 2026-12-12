# Knowledge Graph and Code Graph design

**Design proposal for desktop and web · 11 December 2026**

An operator opens a completed issue. What led to this change? Which other
decisions cite it? Where is the evidence? The map should let the operator
follow those questions without losing the original issue or the surrounding
project. A developer reviewing the same change starts in a diff and
asks which symbols refer to the changed code, which calls are uncertain and
what tests are connected. Both journeys use one map interface.

The design target is the [AI-COE publications map](https://ai-coe.trilogy.com/publications/).
Use its stable groups, fine curved links, interactive labels, numbered reading
paths, time control and paired callout and reader. Use OpenSymphony's own
navigation, vocabulary, memory records and visibility rules.

This document gives designers and client engineers the screen states to
build and compare. The [shared engine](graph-visualization-engine.md) defines drawing and input.
The [Knowledge Graph](llm-wiki-graph-view-spec.md) and
[Code Graph](code-graph-view-spec.md) specifications define their data and
release checks. The [workbench](../graph-view.md#graph-visualization-workbench)
supplies the data.

## The map on entry

Keep the Task Graph, Knowledge Graph and Code Graph switcher in the compact
application header. Show the active project and connection state. Move secondary
log and model controls into an accessible overflow menu when space runs short.
Remove repeated graph headings and the empty lower inspector from both map
views. Preserve the run context when a diff opens Code Graph.

Use the full remaining window for two adjacent surfaces.

- **Left rail.** In Knowledge Graph, start with the bundle name, search field, Area and Repository
  filters, a count of matching concepts and **Browse all**. Put type, tag,
  freshness, warnings, source kind, link kind, milestone and visibility under
  **More filters**. Hide choices the current data cannot support. Below them
  offer a short list of questions with the number of stops in each path.
- **Code Graph rail.** Use the same control positions for the repository,
  search, Language and Symbol kind. Additional filters include edge kind,
  confidence, diagnostics, freshness, path, community and change status.
  A horizontal switcher selects Atlas, File, Neighborhood or Diff. The lower
  left of the map shows depth and scope or the base and head revisions.
  The rail offers questions relevant to the selected symbol or change.
- **Map.** Place compact clusters around named area or directory buttons.
  Leave white space between clusters. A faint tint behind the marks identifies
  their group. A few hollow diamonds sit between the groups they connect.
  Reserve the upper right for Zoom in, Zoom out and Fit. Keep the date
  histogram or code scope control at lower left and a small legend at lower right.

The map opens settled. Panning moves the camera. Within a scope, filtering,
searching or changing the date adjusts emphasis while the records keep their
places. A different repository, file or neighborhood can have its own layout.

### Window sizes

All dimensions are proposed CSS pixels at default text size. Measure the
available content box after platform chrome and font scaling. Give the map
and reader independent space. The application window should never need a
page scroll to reach the canvas.

| Window | Header and rail | Map and selection |
| --- | --- | --- |
| 1440 × 900 | 56 high, 392 wide rail | About 1048 × 844 for the map. Full key, histogram and a callout up to 480 wide. |
| 1200 × 800 | 56 high, 344 wide rail | About 856 × 744. Full reader and up to three callout rows. The title, summary and first available source fit in the rail without page scroll. |
| 1280 × 720 | 56 high, 344 wide rail | Reserve the lower 104 for the histogram. Collapse the key into a named button before shortening the reader. |
| 800 × 600 | 48 high, search and Browse in a 48-high strip | Keep at least 300 high for the map at rest and with a selection summary. Open a resizable bottom sheet for the reader. Move the relationship rows into the sheet. |
| 390 × 844 web | Compact tabs, search and filter count | Map above a bottom sheet. A tap selects. The sheet offers explicit expansion and a return to the map. |

Use the compact arrangement when the available map would be narrower than
600 or shorter than 480. A deliberately expanded sheet can cover the map.
On collapse, return focus to the initiating control. Never display two
interactive copies of the same callout.

## Knowledge Graph marks

| Mark | Meaning | On activation |
| --- | --- | --- |
| Colored circle with a light rim | One concept, placed once. Size indicates distinct direct links to other concepts. | Select it and open the reader. |
| Named area button with color dot and count | Distinct matching concepts that belong to the area, including secondary members | Toggle that area filter and frame its matches. |
| Hollow diamond | A shared tag, resource or uniquely identified source | List matching concepts and highlight their connections. |
| Labeled group with count and expand control | Several concepts represented together at this scale | Reveal the next level, keeping the parent position as the anchor. |
| Fine curved line | Secondary membership or shared context | Inspect the reason from an endpoint. |
| Solid arrow | A directed, recorded link. The verb in the reader gives its precise meaning. | Follow the target from the reader or callout. |
| Dashed amber curve | Citation involving the selection | Read the citation, its direction and the source when available. |
| Dotted navy line with numbered stops | Reading order | Open a stop or use Previous and Next. |
| Double ring, dashed rim, warning badge | Selection, stale record, diagnostic respectively | Read the corresponding text in the list and reader. |

Count each concept once in the result total. Area counts can overlap.
For example, the shared fixture has **74 concepts in seven areas**. The
remaining 14 records in its 88-node snapshot are the bundle, eight tags and
five source references. Code Intelligence has 16 members, including four
whose fixture primary area is elsewhere. Activating its button must find all 16.
The scoped header reads **16 of 74 concepts · 1 stale · 1 warning**.
Keep whole-bundle diagnostics in a clearly labeled, separate view.

## Shared color, type and density

- Use a white map and rail, near-black text (`#111827`), slate secondary text
  (`#535c6f`), navy emphasis (`#113b6e`) and amber citations (`#986125`).
  In dark mode use a continuous `#101820` surface, `#e8eef5` text,
  `#adbdcf` secondary text, `#99c8ff` emphasis and `#efbb78` citations.
  Give every name an opaque or near-opaque local background. Check contrast
  over the brightest overlapping tint in both themes.
- Start the seven reference groups with blue, teal, ochre, violet, deep slate,
  coral and green. Keep each group's assigned color stable across filters.
  Use the group name in the tooltip, list and reader. Preserve shape and line
  patterns when color is unavailable.
- Use the app's system sans serif. Set the rail heading at 24/29 semibold,
  body at 14/21, area names at 13/18 medium and node names at 12/16 medium.
  Use tabular counts and monospace issue keys. Keep labels in sentence or
  title case. Clamp long labels to two lines and expose the full title on focus.
- Start with a 28-pixel-high group button, 9-pixel color dot, 8-pixel horizontal
  padding, 1-pixel border and fully rounded ends. Reserve space for the button
  when positioning circles. Keep symbols crisp with a 1.25-pixel rim.
  Background lines are 1 pixel at about 16% opacity. A chosen link rises to
  1.6 pixels at 85%. Use a restrained wash that fades to transparent.
- Keep controls on flat surfaces with thin borders and 8-pixel corners.
  Only the active callout and tooltip need elevation. The visible legend and
  a keyboard-accessible **Map key** use the same mark definitions.

## Knowledge Graph walkthrough

The following walkthrough uses the existing desktop fixture. Its named
question is proposed copy. Its five stops and four directed Markdown links
are present in the snapshot.

### 1. Choose a path

Select **How does parsing lead to AST evidence?** in the rail. Fit the path,
fade unrelated concepts to roughly 12% opacity, and keep the relevant area
names. Put the same numbered stops on the map and in the rail.

| Stop | Concept | Fixture concept ID |
| --- | --- | --- |
| 1 | Tree-sitter Provider Skeleton | `concepts/code-intelligence-01` |
| 2 | Query Packs For Supported Agent Languages | `concepts/code-intelligence-02` |
| 3 | Incremental Reparse Scheduling | `concepts/code-intelligence-10` |
| 4 | Language Injection Handling | `concepts/code-intelligence-11` |
| 5 | AST Evidence Citations | `concepts/code-intelligence-12` |

The dotted sequence conveys the suggested reading order. A solid link between
those concepts is labeled **links to**. The path makes no claim about which
change was implemented first or which task blocked another.

### 2. Preview and select

Hover over **Language Injection Handling**. A small tooltip shows the full
title, area and available date. Highlight connected concepts and shared
entities. Pointer exit restores the active path. Keyboard focus previews the
same information without changing the result set.

Select stop 4. Ease the camera until the circle sits near the left quarter
of the usable map. Keep a ring around it and use a short leader to a white
callout. The rail becomes the reader, with **Back to path**, **4 of 5**,
Previous and Next pinned above the title. Bring the selected title into view
even on a long path.

The callout shows the title once and up to three relationships. The following
rows use the direction of the underlying fixture edges.

| Subject | Relationship | Object |
| --- | --- | --- |
| Language Injection Handling | links to | AST Evidence Citations |
| Incremental Reparse Scheduling | links to | Language Injection Handling |
| Memory Context AST Provider Integration | links to | Language Injection Handling |

Each distinct endpoint is operable. Following a concept opens its reader.
A shared entity opens filtered results. **Show all relationships** scrolls the
reader to the full list. The callout stays pinned after pointer exit. If no
safe placement exists, use the reader alone and keep the ring visible.

### 3. Inspect the source

The reader puts a concise summary and the first available source above the
long body. Group outgoing links, incoming links, citations and supporting
records separately. Use the exact source label, provider, repository and
revision when known. A quoted passage needs a source locator. If only the
link exists, show the link.

At stop 2, the fixture associates **Query Packs For Supported Agent Languages**
with **OSYM-900** via `source_supported_by`. Render **supported by** and let the
operator inspect that source. A missing reference gets a visible unavailable
state. Never invent the words of a decision, its proof or a causal verb.

### 4. Leave and return

Selecting the capsule in the Completed row for **VIZ-100** lands on stop 1's
concept. Preserve the task row and page in history. When a capsule contains a supported code reference,
open Code Graph at that target. Back restores the prior concept, filter, camera, reader
scroll and focused control. Escape moves up one level. The two commands serve
different purposes.

## Knowledge Graph search and time

**Search.** The field reads “Find a concept, issue, tag or source”. Show the
matched field beneath each result. Highlight matches on the map as the user
types. Keep the camera still until submission. Clearing a query keeps the
other filters. Browse opens the same ordered list even without a query.

**Entity exploration.** Hovering a diamond previews its name, kind and
participating concept count. Selecting it shows all matching concepts in the
rail. Selecting a second area via Compare shows the intersection and names
both areas. Ordinary area selection replaces the current area filter.

**Time.** The histogram shows dated concepts per month. Selecting a bar reveals
the cumulative set through that month. Play advances one interval at a time.
Pause holds the current frame. **Latest** restores the present. Display
undated records separately. Describe this as a date filter over today's
catalog. Reconstructing past content would require revision history.

**Sparse data.** If there are no supported paths, offer Recent, Needs attention
and Browse all when applicable. If a record has no typed relationships, show
its summary and source availability. If a filter finds nothing, retain its
controls and offer Clear filters. If the map cannot draw, keep search, paths,
the list, reader and links available.

## Code Graph walkthrough

### 1. Read the repository

Open the repository atlas. Place named directory and community buttons
in the same kind of soft territories used for memory areas. The first screen
answers “Where is the code?” without exposing every symbol. Activating a
directory reveals a scoped view of available members. Show the parent path above the results,
with a single command to return to the previous extent.

In the shared fixture the atlas contains `packages`, `packages/graph` and
`packages/ui-core`. Label all three immediately. Mark the stale directory
and its diagnostic. State that directory aggregation omitted 13 nodes and
18 edges. The counts describe the fixture response. Keep them separate from
items hidden by a user filter or by the label budget.

### 2. Follow a symbol

File view groups definitions by their enclosing type or module. Select
`graphReducer` in the file outline. The reader shows its signature,
repository-relative location, freshness, revision and incoming and outgoing
relationships. **Neighborhood** centers the selected symbol. Arrange incoming
references on the left and outgoing references on the right. Place shared
neighbors once. Show a short verb on the active edge. Use directional
arrows even when the view is being traversed backwards.

In the workbench, ask **What does graphReducer reference?** The supplied
neighborhood contains the following two edges. This example describes fixture
data, not a claim about the running application's call graph.

| From | Verb | To | Confidence |
| --- | --- | --- | --- |
| `graphReducer` | references | `codeGraphReducer` | Syntactic |
| `codeGraphReducer` | calls | `renderCodeGraphSurface` | Heuristic |

Offer **Trace to…** for a path between loaded symbols. Number the stops in the
same style as the memory map. Each step retains its own verb and confidence.
Here the route mixes a reference and a possible call. Label it **Relationship
path**. A **Calls only** filter must break that path. Selecting a stop reveals
its evidence. Returning to the path restores the whole route.

### 3. Compare a change

From a run diff, open the enclosing symbol without leaving the review. Keep
the file, selected hunk, scroll offset and active run visible or one action
away. At wide sizes dock the diff below the map with a resize handle. In
compact windows use **Map** and **Diff** tabs with a persistent return control.
Keep the original Run Detail and evidence state mounted or restorable.

In the shared revision fixture, show **1 added · 1 removed · 1 modified**.
`newSymbol` is added, `legacySymbol` is removed and `codeGraphReducer`
is modified. Selecting the added call from `codeGraphReducer` to `newSymbol`
shows its exact confidence and head-side location. A removed symbol opens
the base record. Offer **Who calls this?**, **Which tests reference this?**
and **What changed here?** only where data supports the question. Keep
unresolved targets, partial coverage and skipped files visible.

### Code Graph marks

| Mark | Meaning |
| --- | --- |
| Named button and soft tint | Directory or community. Label the unit of the count. |
| Rounded square, circle, hollow diamond | File or container, symbol, shared external reference respectively. Name the exact type in the reader. |
| Thin or emphasized arrow | Declared link direction. The active verb distinguishes calls, imports, tests, containment and references. |
| Solid, dashed, dotted stroke | Exact, syntactic, heuristic respectively. Preserve this stroke in hover, selection, paths and diffs. |
| Open stub and question mark | Unresolved target. Show a hint only if supplied. |
| Solid, broken or dotted rim | Current, stale or unknown freshness. Keep the selection ring outside the rim. |
| Small plus, minus or change badge | Added, removed or modified. Removed records use a hollow base-side mark. |
| Numbered route stop, warning badge, distance text | Traversal order, diagnostic and reported impact distance are independent. Use separate positions and accessible names. |

Use area or directory color for identity across views. A change badge carries
its own color and text. Keep confidence on the edge even when highlighting a
change. In Code Graph a route uses numbered circles and a broad translucent
underlay behind the actual links. Reserve dotted connectors between stops
for Knowledge Graph reading order so a code route cannot look heuristic.
Update the key on every surface change.

### 4. Cross into memory

The reader's **Related memory** section opens an authorized concept.
**Related work** opens the task when available. Name the reason when the
source provides one, such as a matching symbol key or a cited file. A path
match alone is file-level evidence. Back restores the code target, camera,
confidence filters, revisions and originating diff. A stale target stays
labeled and offers an explicit refresh if available.

## Visual review

Compare the proposed states against the reference at the same viewport.
The [archive overview](https://ai-coe.trilogy.com/publications/) demonstrates
the group spacing and hierarchy. Choose **Where did GraphRAG become useful?**
to inspect a route. Open its [farewell post](https://ai-coe.trilogy.com/publications/#a-farewell-to-trilogy-ai-coe)
to inspect the adjacent relationship card. The map should remain recognizable
through all three states. For Code Graph, compare identical operations at the
same window size. Area and directory selection, path navigation, callout
placement, reader controls and return behavior should feel interchangeable.

Judge the result on whether the operator can see a topic, follow a relationship
and read its evidence while retaining a sense of place. A screenshot of a
populated canvas alone cannot establish that.
