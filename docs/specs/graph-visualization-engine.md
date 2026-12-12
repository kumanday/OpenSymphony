# Shared graph visualization engine

**Technical design proposal · 11 December 2026**

Knowledge Graph and Code Graph use one Canvas 2D engine, one HTML-in-Canvas
integration and one positioned HTML fallback. A change to keyboard navigation,
label placement, camera motion or rendering performance must reach both views.
Each view owns its queries and the meaning of its marks.

Read the [screen design](graph-visualization-design.md) for the visual target.
Engine implementers own this contract. The [memory](llm-wiki-graph-view-spec.md)
and [code](code-graph-view-spec.md) specifications own the domain projections.
The [workbench](../graph-view.md#graph-visualization-workbench) describes the
current application and fixture entry points.

## Technology choices

| Concern | Choice for both clients and both graphs |
| --- | --- |
| Rendering | Browser Canvas 2D paths, text-bearing DOM elements, device-scaled backing store |
| Interactive HTML | Native drawable children or one CSS-transformed sibling layer selected at mount |
| Layout | One Web Worker entry in `@opensymphony/graph` with deterministic cluster, hierarchy and directional presets |
| Application | Existing TypeScript graph reducers, UI core, keyed DOM host and gateway schema |
| Input | Pointer Events, native controls, one spatial index and shared keyboard bindings |
| Visual parity | Common theme tokens, mark definitions, text measurement, fixtures and acceptance suite |

Use the browser platform and existing packages. No second code-only drawing
library or browser engine is required. Keep the current Three.js path available
as a temporary rollback option during qualification. Both map surfaces move
together. The design does not require WebGL, an orbit mode, a new Rust crate
or changes to the Task Graph's SVG dependency view.

## 1. Ownership and frame boundary

| Owner | Responsibility |
| --- | --- |
| Memory, code intelligence and gateway | Authorized source records, canonical identities, redaction, detail reads, diagnostics and update signals |
| Shared graph package | Typed memory and code projections, normalization, adjacency, filters, counts, route resolution, reducer and worker layout |
| UI core scene | World-to-screen transformation, visible marks, curves, label placement, hit regions and camera goals |
| UI core renderer | Canvas lifecycle, measured HTML pool, paint backend, input, animation and disposal |
| App shell | Connection scope, query and detail requests, cross-surface history, rail, live announcements and focus restoration |

The renderer consumes a frame containing a scope generation, layout revision,
viewport, camera, ordered primitives, hit regions and label placements.
A placement carries a stable key, role, content version, CSS-pixel rectangle,
opacity, priority and action target. Primitive geometry and input use the
same projected positions. The renderer emits semantic intents such as
select record, toggle group or follow source. It never fetches data.

Keep the underlying canvas and fallback host keyed across shell refreshes.
The shell's DOM reconciliation already treats canvases as imperative
surfaces. Give the sibling host the same child ownership via
`data-morph-ignore-children`. Only the renderer attaches drawable children
and sets or removes `content`. A routine shell render must preserve the
active backend, focus, pointer capture and selection.

## 2. HTML-in-Canvas and fallback

[Tauri uses WebView2 on Windows and WebKit on macOS and Linux](https://v2.tauri.app/reference/webview-versions/).
Select behavior by runtime capability. The [Chrome 157 introduction](https://developer.chrome.com/blog/html-in-canvas?hl=en)
and [2D API](https://developer.chrome.com/docs/web-platform/html-in-canvas/2d?hl=en)
describe the native path. A working overlay is a release requirement on every
target. Keep the webview and packaging choices independent of API availability.

1. Acquire the 2D context on a fresh canvas. Detect callable
   `drawElementImage` and `requestPaint`. Honor `?fixtures&nohic` as a forced
   overlay test. If 2D itself fails, keep the complete rail and list.
2. On the native path set `content="drawable"`, attach the pooled HTML
   elements as direct children with `drawable`, and handle `paint`. Use a
   focusable, named graph region with visible instructions. Keep controls
   accessible to assistive technology. Avoid an image role that suppresses
   interactive descendants.
3. In the frame scheduler, update element contents and visibility, read
   changed measurements together, solve placement, then request paint.
   Inside `paint` draw the latest valid frame, including
   `ctx.drawElementImage(element, x, y, width, height)` for displayed
   elements. Preserve the 2D API's automatic geometry synchronization.
   Apply no second CSS transform to drawable children.
4. For fallback remove drawable mode, move the same elements to the
   sibling overlay, and position them by translation and scale from origin
   zero. Match visibility, z-order and opacity. Only interactive elements
   accept pointer input. The controls and reader outside the canvas are
   ordinary DOM on both paths.
5. If paint records are temporarily unavailable, retry on the next paint.
   After two consecutive failed attempts, or no initial paint within 250 ms
   in a visible window, switch once to overlay for that mount. Preserve the
   focused element by key. Disconnect stale paint handlers and timers.
   Never leave duplicate controls or an unbounded redraw loop.

Use a resize observer. Allocate backing dimensions from CSS size and device
pixel ratio with a tested memory cap. Apply the resulting scale once at the
context boundary. Calculate pointer coordinates from the actual bounding
rectangle in CSS pixels. Re-measure on font readiness, scale, theme, text or
viewport change. Follow [browser geometry and paint guidance](https://developer.chrome.com/docs/modern-web-guidance/guides/visual-design/expose-canvas-content-to-browser-features?hl=en)
when hiding a pooled element. Remove hidden controls from hit testing, focus
order and the accessibility tree together.

## 3. Drawing and label placement

Draw cached group tints, secondary curves, active links, route lines,
file squares, diamonds, circles, arrowheads, selection rings, stop numbers and the card
leader. Draw HTML names, group buttons and the callout in ascending priority.
The fixed map controls and tooltip sit above the scene. Reserve their
rectangles before drawing. Reuse tint tiles at bounded resolution. Clip
off-screen geometry and trim arrowheads to the receiving mark.

Measure each label by key and content version. Reserve the selected mark,
callout and active stop numbers first. Next place keyboard focus, hover,
active route titles, relevant group buttons, matching records and then
background names. Test candidates to the right, left, above and below.
Prefer the last valid position. Reject intersections with occupied rectangles
or viewport edges. Omit the lowest-priority labels when space runs out.
For a small scope, request a name for every returned mark even at fit zoom.
For denser views promote route stops and the strongest local matches, then
reveal more titles as the camera zooms. Every omitted item remains in the list. Keep the focused item mounted
or explicitly transfer focus before recycling it.

Try the callout on the right of the selected mark, then the left, then use
the rail. Fit the target and card together. If a user pans the selection
off-screen, retain the reader and expose **Return to selection**. A tooltip
must never cover the selected card.

Use a single pending animation frame. Stop scheduling once the camera,
opacity and date have settled. A static scene can repaint in response to a
native HTML paint invalidation. On unmount cancel frames, pending reads,
input capture, observers, timers and worker jobs. Release scene buffers and
clear both hosts.

## 4. Shared scene contract

The renderer accepts a normalized scene, never raw gateway responses. Keep
`MemoryGraphSnapshot`, `CodeGraphSnapshot` and `CodeDiffOverlay` distinct.
Replace the code-to-memory kind casts in `codeGraphSnapshotForRendering` with
two typed projectors that produce the same scene representation. Keep source
records in domain-owned maps. No merged gateway schema is needed.

| Scene input | Required semantics |
| --- | --- |
| Context | Surface, generation, authorization scope key, resource ID, query key, layout revision and optional comparison identity |
| Group | Stable ID, label, resident IDs, full membership index, count unit, expandable flag and expansion target |
| Mark | Stable key, domain reference, visual role, home group, radius, displayed name, optional type, freshness, diagnostic and delta fields |
| Link | Stable key, both endpoints or an unresolved hint, direction, original kind, display verb, evidence reference, optional confidence and delta |
| Route | Ordered mark keys, optional source link per step, traversal direction, route kind and coverage |
| Coverage | Accessible totals when known, returned counts, server omissions and reasons, filtered counts and display aggregation |
| Navigation | Active filters, camera, preview, keyboard focus, committed selection, reader anchor and originating surface |

Use discriminated domain references. A memory concept key includes bundle and
concept ID. A code symbol key includes repository and `symbol_key`. Keep revision,
run and comparison side in the content and query keys. Deduplicate the same
logical symbol across a diff while retaining both versions. A removed symbol
can only open the base side. Keep helper IDs for UI aggregates separate from
canonical deep-link targets.

**Projection order.** Start from an authorized response. Normalize IDs, retain
unresolved records separately, and build stable lookup keys. Join the
matching overlay once before filtering on delta, then build incoming and
outgoing indexes from the combined records. Apply scope, date and link
filters before traversal. Compute scoped counts and path candidates before
display aggregation. Resolve member IDs to visible representatives, group
parallel edges by direction, kind and confidence, then cull and place labels.
Retain a mapping to individual records. A mixed-confidence bundle must show
a breakdown or split into strokes. A renderer must never promote it to exact.

## 5. Layout and camera

Use world coordinates independent of window dimensions. Start a cold layout
from sorted stable keys and a deterministic seed derived from surface,
bundle or repository, layout preset and structural scope. Honor an explicit
code layout seed. Never seed from request time, event cursor or label order.

| Preset | Inputs | Placement rule |
| --- | --- | --- |
| Cluster | Memory areas or code directories and communities | Seat named groups, then members, then shared entities. |
| Hierarchy | Code File or an explicitly expanded directory | Retain parent order and group children by container. Put external links on the boundary. |
| Directional | Code Neighborhood | Center the target. Arrange bounded inbound and outbound layers on opposite sides. |
| Emphasis only | Memory neighborhood, route, comparison, filters, date and code diff | Keep common positions. Add new or base-only records to free slots near their anchors. |

### Cluster placement

1. Estimate a group radius from the sum of member disk areas plus a central
   clearing for its measured label. Reserve margins between disks. Position
   larger groups first, breaking ties by stable key. A group with no resident
   marks remains discoverable in the rail if it has secondary members.
2. Pull groups together using distinct represented relationships with a
   capped, normalized contribution per record. Limit the effect of broad
   memberships and shared hubs. Keep a minimum separation of both radii plus
   a gutter. For sparse data use deterministic packing without implied links.
3. Place a concept or symbol once. Apply weaker attraction to selected secondary
   groups. Place shared diamonds near the weighted center of their visible
   participants. Solve local collisions against neighboring marks and button
   clearings. Use a spatial grid or quadtree, avoiding a full pair scan per
   iteration. Enforce a bounded iteration and time budget.
4. Publish immutable world positions and an index for picking. Reuse prior
   positions on incremental updates. Seat additions locally. Reserve a
   deliberate **Repack** action for widespread changes. A result filter or
   resize must never randomize the layout.

Send only compact topology, group weights, dimensions and stable keys to the
worker. Keep text measurement and rendering on the UI thread. Tag requests and
responses with scope generation, layout revision and request ID. Supersede
queued jobs, cooperatively cancel long work and ignore late completions.
If the worker fails, render bounded aggregates or small layouts in yielding
batches and keep the list operable.

### Motion and bounds

Project a world point by subtracting the camera center, multiplying by zoom,
then adding the center of the usable rectangle. Use the inverse for picking
and cursor-anchored zoom. Fit iteratively because label and card dimensions
stay in screen pixels. Reserve actual occlusions, including run dock, compact
sheet, key, histogram, badges and tool stack. Keep the selected mark and all
numbered stops inside the fitted bounds. If a route crowds a small viewport,
prioritize stop numbers over titles and retain full titles in the rail.

Start with 130 ms camera and 90 ms opacity time constants, using elapsed-time
exponential easing. Interruption takes effect from the current drawn position.
Pan and pinch track the pointer directly. Pause animations while hidden.
Reduced motion resolves camera and opacity immediately, with manual date
stepping available. No automatic archive playback on workspace entry.

## 6. Interaction and navigation

| Input | Shared outcome |
| --- | --- |
| Hover or keyboard preview | Show the mark's name, type, scope and status. Highlight direct relationships. Exit restores the committed selection. |
| Click, tap or Enter | Select exactly one record and open its card and reader. A group button filters or expands according to its labeled action. |
| Double-click or explicit Neighborhood | Focus the one-hop view. Allow an explicit second hop. Coalesce repeated requests. |
| Background drag, wheel or pinch | Pan or zoom at the pointer or pinch midpoint. A drag over four CSS pixels suppresses click. Cancel capture cleanly. |
| Plus, minus, zero | Zoom in, zoom out, fit the active extent. Fit preserves filters and selection. |
| Tab, arrows, Home, End | Tab moves between controls. Arrows and Home/End move the preview in the active ordered list or route. Enter commits it. |
| Escape | Dismiss an open popup, then the selection, then the path or drill level, one action per press. |
| Back or Forward | Restore an actual navigation entry, including the prior surface. |
| Cmd/Ctrl+K | Focus the current search. Ignore graph shortcuts during editing, composition or an open modal. |

Input arbitration starts with native controls and the card, then numbered
stops, marks and finally background. Do not initiate pan or selection while
a user selects text or operates a drawable button. Resolve overlapping
targets by proximity then stable ID. Offer the equivalent list action for
small marks and accessible names for every control.

Store one in-memory history per connection and authorization scope. Include
surface, bundle or repository, run and base/head where relevant, filters,
date, route, selection, camera, focused key, reader scroll and source task or
diff anchor. Push explicit navigation, coalesce search edits, and replace
continuous camera moves. Keep preview out of history. Surface switching
restores each surface's last entry. Back across a link restores the caller.
Validate targets against the active scope again on restore.

## 7. Live data, privacy and lifecycle

- Assign a new generation before switching profile, gateway, user, project
  or visibility. Cancel pending work, clear old pixels, accessible DOM, reader,
  cached details, history and graph cursors for that context. Check ownership
  on success, failure and cleanup, including deferred paints and worker replies.
- Within a scope, track navigation requests separately from content and
  geometry revisions. A stale finalizer cannot clear a newer request. Apply
  only matching bundle, repository, run and revision results. Invalidate
  related-memory chips on a memory update without resetting the code camera.
- Coalesce updates by resource. Reconcile the active graph independently of
  task and run refresh. Preserve last good data for transient same-scope
  failures with a visible freshness message. Clear inaccessible data immediately
  on permission loss. Never carry it into an error screen for another profile.
- Diff the structural inputs, including endpoints, direction, home membership
  and radii. Refresh changed labels, counts and styles without rebuilding
  unchanged geometry. A changed label invalidates its measurement. A vanished
  selection dismisses its card, restores a sensible focus target and announces
  the change. Do not silently select the next record.
- Keep raw payloads, snippets and credentials out of scene diagnostics and
  URLs. Construct labels from text and approved markup only. Existing source
  redaction, link parsing, snippet policy and clipboard gates apply to both
  backends. No graph query may widen the accessible scope.

## 8. Performance and acceptance

These are proposed targets. Measure warm and cold runs separately. Record
hardware, OS, browser or packaged webview, device scale, backend, input sizes,
projection and layout time, time to first usable state, p50/p95 interaction
and frame times, live label count and memory after repeated view changes.
Report network and indexing time separately.

- Target 500 ms from loaded data to interaction for a 500-node scene and
  p95 under 100 ms for a cached selection. Aim for a 16.7 ms typical frame
  during pan, with p95 under 33 ms at the reference viewport after aggregation.
- Begin with a hard budget of 80 simultaneous map text labels including
  groups, focus, route labels and hovered neighbors. Reserve one selected card
  with at most three rows and one tooltip separately. Window the result list.
  At high density show named expandable groups, never anonymous dots.
- Exercise 400/401 and 9,999/10,000 transitions, a 5,000-neighbor hub,
  20,000 memory nodes, 5,000/20,000 and 20,000/80,000 code node/edge sets,
  and the 50,000-symbol repository atlas. No sudden force-to-grid change,
  empty aggregate labels or unbounded hover DOM. Show every imposed limit.
- Run identical scripted journeys on a native-capable browser, forced overlay
  and packaged Tauri. Record the selected backend. Include macOS WKWebView,
  Windows WebView2 and Linux WebKitGTK in the release matrix. Missing platform
  evidence stays explicitly unverified. Compare positions within one CSS pixel
  for identical measured inputs. Verify actual click, keyboard, focus and text
  selection at 1× and 2× and after resizing. Account for platform fonts when
  comparing screenshots.
- At 1440 × 900, 1200 × 800, 1280 × 720, 800 × 600 and 390 × 844, check both
  themes, large text, reduced motion, screen-reader navigation and absent
  canvas. A selected label, card and fixed control must never cover one another.
  Ensure list and reader can complete both walkthroughs without the map.
- For both surfaces test native paint failure mid-selection, disabled worker,
  rapid switching, reordered responses, profile switch with the same resource
  ID, disappearance of a selected record and repeated mount/dispose. Verify no
  duplicate listeners, hidden focus stops, detached workers or repeating idle
  frames.

## 9. Integration and rollback

Exercise both projectors with the [shared fixtures](../graph-view.md#graph-visualization-workbench)
before connecting live reads. Extend those fixtures for dated memory,
high-overlap areas, ambiguous references, mixed-confidence edges, cycles,
removed symbols, missing revisions and cross-surface links. Keep scene math in
the existing scene-test suite and retain THREE.js projection parity while the
orbital renderer is supported. Add inverse-transform, anchored zoom, collision,
backend parity and label-count tests for the new engine.

Use one reversible client switch for both surfaces during qualification.
Force overlay independently to diagnose HTML-in-Canvas. Preserve current
deep links and server contracts so rollback needs no data changes. Keep
the existing WebGL tests for the retained renderer. Require real painted
marks, usable HTML controls and the two fixture journeys for the new path.
Do not retire the legacy backend or its dependency until both surfaces meet
the agreed release checks.
