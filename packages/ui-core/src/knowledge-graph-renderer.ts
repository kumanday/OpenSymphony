import {
  codeDeepLinkForFile,
  codeDeepLinkForSymbol,
  codeDeepLinkPrefix,
  formatCodeDeepLink,
  codeEdgeVisualStyle,
  codeGraphNodeDeltaStatus,
  codeGraphSnapshotForRendering,
  normalizeCodeDiffOverlay,
  codeNodeVisualStyle,
  formatMemoryDeepLink,
  type GraphLayoutEdge,
  memoryDeepLinkForGraphNode,
  type GraphLayoutResult,
  type CodeGraphNode,
  type CodeGraphFilters,
  type CodeGraphSnapshot,
  type CodeGraphState,
  type CodeSymbolDetail,
  type GraphState,
  type MemoryConceptDetail,
  type MemoryGraphNode,
  type MemoryGraphSnapshot,
} from "@opensymphony/graph";
import { graphHtml, disposeGraphHtml, type GraphLabel } from "./graph-html.js";
import { escapeAttr, escapeHtml } from "./html.js";
import { renderMemoryMarkdown } from "./memory-markdown.js";
import {
  advanceCameraToward,
  buildGraphScene,
  defaultCameraForLayout,
  dollyCamera,
  frameWorldPoints,
  hitTestHull,
  hitTestScene,
  nodeEmphasisColor,
  panCamera,
  unprojectToPlaneThroughPoint,
  worldNodesFor,
  worldToLayout,
  type GraphCameraState,
  type GraphScene,
  type KnowledgeGraphViewState,
  type SceneViewport,
  type WorldNode,
} from "./knowledge-graph-scene.js";

export { createKnowledgeGraphViewState } from "./knowledge-graph-scene.js";
export type { KnowledgeGraphViewState } from "./knowledge-graph-scene.js";

const lightGraphSurfaceColor = "#eef1f4";
const darkGraphSurfaceColor = "#0f151b";

export interface KnowledgeGraphSurface {
  snapshot: MemoryGraphSnapshot | null;
  layout: GraphLayoutResult | null;
  state: GraphState;
  /** Cached capsule detail for the selected concept (null while loading). */
  conceptDetail?: MemoryConceptDetail | null;
  conceptDetailError?: string | null;
}

export interface KnowledgeGraphMountOptions {
  snapshot: MemoryGraphSnapshot | null;
  layout: GraphLayoutResult | null;
  selectedNodeIds: readonly string[];
  view: KnowledgeGraphViewState;
  matches?: ReadonlySet<string>;
  onSelect(nodeId: string): void;
  onFocus(nodeId: string): void;
  /** Click on an area cloud in the zoomed-out view: drill into that community. */
  onSelectArea?(areaId: string): void;
  nodeStyle?(node: WorldNode): {
    color?: string;
    opacity?: number;
    borderStyle?: "solid" | "dashed" | "dotted";
    freshnessLabel?: string;
  } | undefined;
  edgeStyle?(edge: GraphLayoutEdge): {
    color?: string;
    opacity?: number;
    lineStyle?: "solid" | "dashed" | "dotted";
  } | undefined;
}

export interface CodeGraphSurface {
  snapshot: CodeGraphSnapshot | null;
  layout: GraphLayoutResult | null;
  state: CodeGraphState;
  filtersOpen?: boolean;
  symbolDetail?: CodeSymbolDetail | null;
  detailError?: string | null;
  rawRecord?: boolean;
}

export function renderKnowledgeGraphSurface(surface: KnowledgeGraphSurface): string {
  const { snapshot, state } = surface;
  const status = state.layoutStatus;
  const metrics = snapshot?.metrics;
  const summary = snapshot
    ? `${snapshot.nodes.length} nodes / ${snapshot.edges.length} edges / ${metrics?.stale_concept_count ?? 0} stale / ${metrics?.warning_count ?? 0} warnings`
    : "No graph snapshot";
  // Home affordance: once the operator narrows the view (neighborhood focus,
  // a selection, or a non-atlas mode) there must always be a one-click path
  // back to the full graph.
  const narrowed = state.mode !== "atlas"
    || state.focusedNodeId !== null
    || state.selectedNodeIds.length > 0;
  const resetButton = narrowed
    ? `<button type="button" class="os-icon-button os-kg-reset" data-kg-reset data-testid="knowledge-graph-reset" title="Show the full graph (Esc)">Show full graph</button>`
    : "";
  return `
    <div class="os-knowledge-graph" data-testid="knowledge-graph-renderer" data-layout-status="${escapeAttr(status)}">
      <div class="os-knowledge-toolbar">
        <div>
          <strong>Knowledge Graph</strong>
          <span data-testid="knowledge-graph-metrics">${escapeHtml(summary)}</span>
        </div>
        ${resetButton}
        ${renderStatus(surface.state)}
      </div>
      ${renderBreadcrumb(surface)}
      <div class="os-knowledge-stage" data-kg-stage>
        <canvas data-morph-ignore-children tabindex="0" role="group" class="os-knowledge-canvas" data-testid="knowledge-graph-canvas" aria-label="Knowledge Graph canvas"></canvas>
        <div class="os-knowledge-labels" data-kg-labels data-morph-ignore-children></div>
        <div class="os-map-controls" role="group" aria-label="Map camera">
          <button type="button" data-camera="in" aria-label="Zoom in">+</button>
          <button type="button" data-camera="out" aria-label="Zoom out">−</button>
          <button type="button" data-camera="fit" aria-label="Fit all visible records">Fit</button>
        </div>
        <span class="os-kg-controls-hint" aria-hidden="true">drag pan &middot; scroll zoom &middot; click area to drill in &middot; esc to back out</span>
      </div>
    </div>
  `;
}

export function renderCodeGraphSurface(surface: CodeGraphSurface): string {
  const { snapshot, state } = surface;
  const selectedRepo = state.repos?.repos.find((repo) => repo.repo_id === state.repoId) ?? null;
  const indexReport = state.indexReport?.repo_id === state.repoId ? state.indexReport : null;
  const indexing = state.indexing || indexReport?.status === "accepted" || indexReport?.status === "progress"
    || selectedRepo?.index_status === "queued" || selectedRepo?.index_status === "indexing";
  const diffOverlay = state.mode === "diff" && state.diffOverlay
    ? normalizeCodeDiffOverlay(state.diffOverlay)
    : null;
  const formatCount = (value: number) => value.toLocaleString("en-US");
  const snapshotTruncation = snapshot?.truncation;
  const diffTruncation = state.mode === "diff" ? state.diffOverlay?.truncation : null;
  const truncation = {
    nodes_dropped: (snapshotTruncation?.nodes_dropped ?? 0) + (diffTruncation?.nodes_dropped ?? 0),
    edges_dropped: (snapshotTruncation?.edges_dropped ?? 0) + (diffTruncation?.edges_dropped ?? 0),
    reason: [snapshotTruncation?.reason, diffTruncation?.reason].filter((reason): reason is string => Boolean(reason)).join("; ") || null,
  };
  const hasTruncation = truncation.nodes_dropped > 0 || truncation.edges_dropped > 0;
  const hasPartialCoverage = Boolean(
    (selectedRepo?.coverage_limited ?? indexReport?.skipped_files.length)
      || diffOverlay?.unanalyzed_files.length,
  );
  const repositoryHasNoBaseline = !selectedRepo
    || (selectedRepo.indexed !== true
      && selectedRepo.document_count === 0
      && !selectedRepo.indexed_at
      && !selectedRepo.head_revision);
  const emptySnapshot = repositoryHasNoBaseline && (!snapshot || snapshot.nodes.length === 0);
  const truncationSummary = hasTruncation
    ? ` Truncated ${formatCount(truncation.nodes_dropped)} nodes and ${formatCount(truncation.edges_dropped)} edges${truncation.reason ? `: ${truncation.reason}` : "."}`
    : " No records were truncated.";
  const summary = snapshot
    ? `${formatCount(snapshot.nodes.length)} nodes / ${formatCount(snapshot.edges.length)} edges${hasTruncation ? ` / ${formatCount(truncation.nodes_dropped)} nodes + ${formatCount(truncation.edges_dropped)} edges truncated${truncation.reason ? `: ${truncation.reason}` : ""}` : ""}`
    : "No code graph snapshot";
  const accessibleSummary = snapshot
    ? `Code Graph ${state.mode} mode for ${snapshot.repo_id}: ${snapshot.nodes.length} nodes and ${snapshot.edges.length} edges.${truncationSummary} ${diffOverlay ? `${diffOverlay.edge_deltas.length} topology edge changes and ${diffOverlay.module_connection_deltas.length} module connection changes. ${diffOverlay.blast_radius.reduce((count, entry) => count + entry.inbound.length + entry.outbound.length, 0)} detailed blast-radius relationships. ` : ""}${state.runId ? "Workspace-composed view. " : "Baseline view. "}${hasPartialCoverage ? "Partial coverage. " : ""}${state.stale ? "Refreshing." : ""}`
    : `Code Graph has no loaded snapshot. ${state.repoId ? "Index the configured repository to begin." : "No configured repository is available."}`;
  const narrowed = state.mode !== "atlas" || state.selectedNodeIds.length > 0 || state.path !== null || state.symbolKey !== null;
  const diffUnavailable = !state.baseRevision || !state.headRevision;
  return `
    <div class="os-knowledge-graph os-code-graph" data-testid="code-graph-renderer" data-layout-status="${escapeAttr(state.layoutStatus)}">
      <div class="os-knowledge-toolbar os-code-graph-toolbar">
        <div>
          <strong>Code Graph</strong>
          <span data-testid="code-graph-metrics">${escapeHtml(summary)}</span>
        </div>
        <div class="os-segmented" data-testid="code-graph-mode-toggle">
          ${(["atlas", "file", "neighborhood", "diff"] as const).map((mode) =>
            `<button type="button" class="${state.mode === mode ? "is-selected" : ""}" data-code-mode="${mode}"${(mode === "diff" && diffUnavailable) || emptySnapshot ? " disabled" : ""}>${mode[0].toUpperCase()}${mode.slice(1)}</button>`).join("")}
        </div>
        ${narrowed ? `<button type="button" class="os-icon-button os-kg-reset" data-code-reset data-testid="code-graph-reset">Show full graph</button>` : ""}
        ${emptySnapshot ? "" : `<button type="button" data-code-index${indexing ? " disabled" : ""}>${selectedRepo?.index_status === "failed" || state.indexError ? "Retry indexing" : "Refresh index"}</button>`}
        <span class="os-kg-status" data-testid="code-graph-status">${escapeHtml(indexing ? "Indexing repository…" : selectedRepo?.index_status === "failed" ? "Indexing failed" : state.layoutStatus === "failed" ? state.layoutError ?? "Unavailable" : state.stale ? "Refreshing" : state.layoutStatus === "ready" ? "Ready" : "Idle")}</span>
      </div>
      ${renderCodeGraphProvenance(surface, hasTruncation, hasPartialCoverage)}
      ${emptySnapshot ? renderCodeGraphIndexState(surface) : renderCodeGraphFilters(surface)}
      ${renderCodeBreadcrumb(state)}
      ${emptySnapshot ? "" : renderCodeGraphTopologySummary(state)}
      <p id="code-graph-screen-reader-summary" class="os-sr-only" data-testid="code-graph-screen-reader-summary" role="status" aria-live="polite">${escapeHtml(accessibleSummary)}</p>
      ${emptySnapshot ? "" : `<div class="os-knowledge-stage" data-kg-stage>
        <canvas class="os-knowledge-canvas os-code-graph-canvas" data-testid="code-graph-canvas" data-morph-ignore-children tabindex="0" role="group" aria-label="Code Graph canvas" aria-describedby="code-graph-screen-reader-summary"></canvas>
        <div class="os-knowledge-labels" data-kg-labels data-morph-ignore-children></div>
        <div class="os-map-controls" role="group" aria-label="Map camera">
          <button type="button" data-camera="in" aria-label="Zoom in">+</button>
          <button type="button" data-camera="out" aria-label="Zoom out">−</button>
          <button type="button" data-camera="fit" aria-label="Fit all visible records">Fit</button>
        </div>
        <span class="os-kg-controls-hint" aria-hidden="true">drag pan &middot; scroll zoom &middot; double-click neighborhood &middot; esc to back out</span>
      </div>`}
    </div>
  `;
}

function renderCodeGraphProvenance(
  surface: CodeGraphSurface,
  hasTruncation: boolean,
  hasPartialCoverage: boolean,
): string {
  const { state } = surface;
  const repo = state.repos?.repos.find((candidate) => candidate.repo_id === state.repoId);
  const short = (sha?: string | null) => sha && /^[0-9a-f]{40,64}$/i.test(sha) ? sha.slice(0, 8) : sha;
  const revision = repo?.observed_target_revision
    ?? state.indexReport?.head_revision
    ?? state.headRevision
    ?? (repo?.index_status ? "Unverified" : repo?.head_revision)
    ?? "Not indexed";
  const indexed = [repo?.indexed_branch, short(repo?.head_revision)].filter(Boolean).join(" ") || "Not indexed";
  const updating = repo?.index_status === "checking" || repo?.index_status === "queued" || repo?.index_status === "indexing";
  const progress = state.indexReport?.status === "progress" ? state.indexReport.parsed_files : 0;
  const message = updating
    ? progress ? `${progress.toLocaleString("en-US")} files parsed` : null
    : repo?.last_index_error ?? state.indexError ?? (repo?.freshness === "stale"
      ? "The graph differs from the integration branch. Refresh the index."
      : repo?.freshness === "unknown" && repo.indexed && repo.index_status !== "disabled"
        ? "Target unverified. Check repository access." : null);
  const statuses = [
    state.runId ? "Workspace-composed" : "Baseline",
    repo?.freshness,
    repo?.index_status,
    state.stale ? "Stale" : null,
    hasTruncation ? "Truncated" : null,
    hasPartialCoverage ? "Partial coverage" : null,
  ].filter((value): value is string => Boolean(value));
  return `<dl class="os-code-provenance" data-testid="code-graph-provenance">
    <div><dt>Indexed</dt><dd>${escapeHtml(indexed)}</dd></div>
    <div><dt>Target revision</dt><dd data-testid="code-graph-target-revision">${escapeHtml([repo?.target_branch, short(revision)].filter(Boolean).join(" "))}</dd></div>
    ${repo?.indexed_at ? `<div><dt>Indexed at</dt><dd>${escapeHtml(repo.indexed_at)}</dd></div>` : ""}
    ${message ? `<div role="status"><dt>Index</dt><dd>${escapeHtml(message)}</dd></div>` : ""}
    ${state.selectionNotice ? `<div role="status"><dt>Selection</dt><dd>${escapeHtml(state.selectionNotice)}</dd></div>` : ""}
    <div><dt>View</dt><dd data-testid="code-graph-view-provenance">${escapeHtml(statuses.join(" · "))}</dd></div>
  </dl>`;
}

function renderCodeGraphIndexState(surface: CodeGraphSurface): string {
  const { state } = surface;
  const report = state.indexReport?.repo_id === state.repoId ? state.indexReport : null;
  const repo = state.repos?.repos.find((candidate) => candidate.repo_id === state.repoId);
  const repoLabel = repo?.display_root ?? state.repoId ?? "configured repository";
  const running = repo?.index_status === "indexing" || repo?.index_status === "queued" || state.indexing || report?.status === "accepted" || report?.status === "progress";
  const failed = report?.status === "failed" || report?.status === "unavailable" || Boolean(state.indexError);
  const coverage = report
    ? `${report.parsed_files.toLocaleString("en-US")} files parsed · ${report.persisted_documents.toLocaleString("en-US")} documents · ${report.persisted_symbols.toLocaleString("en-US")} symbols · ${report.persisted_edges.toLocaleString("en-US")} edges`
    : "No indexed files yet";
  const diagnostics = [...new Set([
    ...(state.indexError ? [state.indexError] : []),
    ...(report?.diagnostics ?? []),
  ])];
  const skipped = report?.skipped_files ?? [];
  const status = running
    ? "Indexing repository…"
    : failed
      ? "Indexing failed"
      : report?.status === "completed"
        ? skipped.length > 0 ? "Indexed with partial coverage" : "Index complete; refresh the graph"
        : "Repository is not indexed";
  return `<section class="os-code-index-empty" data-testid="code-graph-index-empty" aria-labelledby="code-graph-index-title">
    <h3 id="code-graph-index-title">${escapeHtml(status)}</h3>
    <p>Build the target-branch Code Graph for <strong>${escapeHtml(repoLabel)}</strong>.</p>
    <p class="os-code-index-coverage" data-testid="code-graph-index-coverage">${escapeHtml(coverage)}${skipped.length > 0 ? ` · ${skipped.length.toLocaleString("en-US")} skipped` : ""}</p>
    ${diagnostics.length > 0 ? `<div class="os-code-index-diagnostics" role="alert"><strong>Diagnostics</strong><ul data-testid="code-graph-index-diagnostics">${diagnostics.map((diagnostic) => `<li>${escapeHtml(diagnostic)}</li>`).join("")}</ul></div>` : ""}
    <button type="button" data-code-index data-testid="code-graph-index"${running ? " disabled aria-busy=\"true\"" : ""}>${failed ? "Retry indexing" : "Index repository"}</button>
  </section>`;
}

export function renderCodeGraphFilters(surface: CodeGraphSurface): string {
  const { snapshot, state } = surface;
  const filters = state.filters;
  const filterCount = Object.entries(filters).reduce((count, [key, value]) => {
    if (key === "diagnostics") return count + (value === "all" ? 0 : 1);
    return count + (Array.isArray(value) ? value.length : 0);
  }, 0);
  const repoValues = state.repos?.repos.map((repo) => repo.repo_id) ?? [];
  const languageValues = [
    ...((state.repos?.repos ?? []).flatMap((repo) => repo.languages)),
    ...(snapshot?.nodes.map((node) => node.language).filter((value): value is string => Boolean(value)) ?? []),
  ];
  const nodeValues = snapshot?.nodes.map((node) => node.symbol_kind).filter((value): value is string => Boolean(value)) ?? [];
  const edgeValues = snapshot?.edges.map((edge) => edge.kind) ?? [];
  const communityValues = snapshot?.communities.map((community) => community.id) ?? [];
  const groups: Array<[Exclude<keyof CodeGraphFilters, "diagnostics" | "pathPrefixes">, string, string[]]> = [
    ["repoIds", "Repository", repoValues],
    ["languages", "Language", languageValues],
    ["symbolKinds", "Symbol kind", nodeValues],
    ["edgeKinds", "Edge kind", edgeValues],
    ["confidences", "Confidence", ["exact", "syntactic", "heuristic"]],
    ["freshness", "Freshness", ["current", "stale", "unknown"]],
    ["communities", "Community", communityValues],
  ];
  if (state.mode === "diff" && state.diffOverlay) {
    groups.push(["deltaStatuses", "Delta status", ["added", "removed", "modified", "unchanged"]]);
  }
  const checkboxGroups = groups.map(([key, label, rawValues]) => {
    const values = [...new Set(rawValues)].sort();
    if (values.length === 0) return "";
    const selected = new Set(filters[key] as readonly string[]);
    return `<fieldset class="os-code-filter-group"><legend>${escapeHtml(label)}</legend>${values.map((value) => `
      <label><input type="checkbox" data-code-filter="${key}" data-code-filter-value="${escapeAttr(value)}" ${selected.has(value) ? "checked" : ""} /> ${escapeHtml(value)}</label>
    `).join("")}</fieldset>`;
  }).join("");
  return `
    <details class="os-code-filters" data-testid="code-graph-filters"${surface.filtersOpen ? " open" : ""}>
      <summary>Filters${filterCount > 0 ? ` (${filterCount})` : ""}</summary>
      <div class="os-code-filter-grid">
        ${checkboxGroups}
        <label class="os-code-filter-path">Path prefix
          <input type="text" data-code-filter="pathPrefixes" value="${escapeAttr(filters.pathPrefixes.join(", "))}" placeholder="packages/graph/" />
        </label>
        <label class="os-code-filter-diagnostics">Diagnostics
          <select data-code-filter="diagnostics">
            ${["all", "with_diagnostics", "without_diagnostics"].map((value) => `<option value="${value}" ${filters.diagnostics === value ? "selected" : ""}>${value.replaceAll("_", " ")}</option>`).join("")}
          </select>
        </label>
        <button type="button" data-code-filter-reset>Reset filters</button>
      </div>
    </details>
  `;
}

function renderCodeBreadcrumb(state: CodeGraphState): string {
  if (state.breadcrumbs.length === 0) return "";
  const crumbs = [`<button type="button" data-code-crumb="-1">Repo</button>`];
  state.breadcrumbs.forEach((crumb, index) => {
    crumbs.push(
      index === state.breadcrumbs.length - 1
        ? `<span aria-current="location">${escapeHtml(crumb.label)}</span>`
        : `<button type="button" data-code-crumb="${index}">${escapeHtml(crumb.label)}</button>`,
    );
  });
  return `<nav class="os-kg-breadcrumb os-code-breadcrumb" data-testid="code-graph-breadcrumb" aria-label="Code Graph drill path">${crumbs.join(`<span class="os-kg-crumb-sep" aria-hidden="true">&rsaquo;</span>`)}</nav>`;
}

function renderCodeGraphTopologySummary(state: CodeGraphState): string {
  const overlay = state.mode === "diff" && state.diffOverlay
    ? normalizeCodeDiffOverlay(state.diffOverlay)
    : null;
  if (!overlay) return "";
  const edgeItems = overlay.edge_deltas.map((delta) => {
    const side = delta.after ?? delta.before;
    const target = side?.target_symbol_key ?? side?.target_hint ?? "unresolved";
    return `<li data-code-topology-status="${escapeAttr(delta.status)}"><strong>${escapeHtml(delta.status)}</strong> edge · ${escapeHtml(side?.kind ?? "unknown")} · ${escapeHtml(target)} · confidence ${escapeHtml(side?.confidence ?? "unknown")}${side?.unresolved ? " · unresolved" : ""}</li>`;
  });
  const connectionItems = overlay.module_connection_deltas.map((delta) => {
    const side = delta.after ?? delta.before;
    return `<li data-code-connection-status="${escapeAttr(delta.status)}"><strong>${escapeHtml(delta.status)}</strong> ${escapeHtml(delta.scope)} connection · ${escapeHtml(delta.source)} → ${escapeHtml(delta.target)} · ${side?.edge_count ?? 0} edge${side?.edge_count === 1 ? "" : "s"}</li>`;
  });
  const radiusItems = overlay.blast_radius.flatMap((entry) => [
    ...entry.inbound.map((relationship) => `<li><strong>inbound</strong> ${escapeHtml(entry.symbol_key)} ← ${escapeHtml(relationship.symbol_key ?? "unresolved")} · ${escapeHtml(relationship.path)} · ${escapeHtml(relationship.confidence)} · distance ${relationship.distance}</li>`),
    ...entry.outbound.map((relationship) => `<li><strong>outbound</strong> ${escapeHtml(entry.symbol_key)} → ${escapeHtml(relationship.symbol_key ?? "unresolved")} · ${escapeHtml(relationship.path)} · ${escapeHtml(relationship.confidence)} · distance ${relationship.distance}</li>`),
  ]);
  const relationshipCount = overlay.blast_radius.reduce((count, entry) => count + entry.inbound.length + entry.outbound.length, 0);
  if (edgeItems.length === 0 && connectionItems.length === 0 && relationshipCount === 0) return "";
  return `
    <section class="os-code-topology-summary" data-testid="code-graph-topology-summary" aria-label="Code Graph topology changes">
      <h3>Topology changes</h3>
      <p>${edgeItems.length} edge changes, ${connectionItems.length} module connection changes, and ${relationshipCount} detailed blast-radius relationships.</p>
      ${edgeItems.length > 0 ? `<h4>Edges</h4><ul class="os-code-topology-list" data-testid="code-graph-topology-edge-list">${edgeItems.join("")}</ul>` : ""}
      ${connectionItems.length > 0 ? `<h4>Module connections</h4><ul class="os-code-topology-list" data-testid="code-graph-topology-connection-list">${connectionItems.join("")}</ul>` : ""}
      ${radiusItems.length > 0 ? `<h4>Blast-radius relationships</h4><ul class="os-code-topology-list" data-testid="code-graph-blast-radius-list">${radiusItems.join("")}</ul>` : ""}
    </section>
  `;
}

export function renderCodeGraphNodeList(
  snapshot: CodeGraphSnapshot | null,
  selectedNodeIds: readonly string[],
  diffOverlay: CodeGraphState["diffOverlay"] = null,
): string {
  if (!snapshot || snapshot.nodes.length === 0) return `<div class="os-empty" data-testid="code-graph-structure-list">No code structure matches the current filters.</div>`;
  const selected = new Set(selectedNodeIds);
  return `
    <ul class="os-kg-list os-code-graph-list" data-testid="code-graph-structure-list" aria-label="Code structure list">
      ${snapshot.nodes.map((node) => {
        const deltaStatus = codeGraphNodeDeltaStatus(node.symbol_key, diffOverlay);
        return `
          <li class="${selected.has(node.id) ? "is-selected" : ""}" data-code-node-kind="${escapeAttr(node.kind)}">
            <button type="button" data-kg-node-id="${escapeAttr(node.id)}" data-code-node-id="${escapeAttr(node.id)}" ${selected.has(node.id) ? `aria-current="true"` : ""}>${escapeHtml(node.label)}</button>
            <span class="os-code-node-meta">${escapeHtml(node.symbol_kind ?? node.kind)} · ${escapeHtml(node.freshness)}</span>
            ${diffOverlay && deltaStatus !== "unchanged" ? `<span class="os-code-delta-badge" data-code-delta-status="${deltaStatus}">${deltaStatus}</span>` : ""}
            ${node.diagnostic_count > 0 ? `<span class="os-code-diagnostic-badge">${node.diagnostic_count} diagnostic${node.diagnostic_count === 1 ? "" : "s"}</span>` : ""}
          </li>
        `;
      }).join("")}
    </ul>
  `;
}

function evidenceNeighbors(
  snapshot: MemoryGraphSnapshot | CodeGraphSnapshot | null, id: string,
): string {
  if (!snapshot) return "";
  const byId = new Map(snapshot.nodes.map((n) => [n.id, n.label]));
  const related = snapshot.edges.filter((edge) => !edge.unresolved && (edge.source_id === id || edge.target_id === id));
  if (!related.length) return "";
  const buttons = related.slice(0, 12).map((edge) => {
    const outgoing = edge.source_id === id;
    const target = outgoing ? edge.target_id : edge.source_id;
    const label = byId.get(target);
    if (!label) return "";
    const relation = "label" in edge && edge.label ? edge.label : edge.kind.replaceAll("_", " ");
    const certainty = "confidence" in edge ? ` · ${edge.confidence}` : "";
    return `<button type="button" data-evidence-neighbor="${escapeAttr(target)}">
        ${outgoing ? "→" : "←"} ${escapeHtml(relation)} · ${escapeHtml(label)}${escapeHtml(certainty)}
      </button>`;
  }).join("");
  return buttons ? `<div class="os-neighbors"><strong>Connections · ${related.length > 12 ? "12 of " : ""}${related.length}</strong>${buttons}</div>` : "";
}

export function renderCodeGraphInspector(surface: CodeGraphSurface): string {
  const snapshot = surface.snapshot;
  const selected = new Set(surface.state.selectedNodeIds);
  const node = snapshot?.nodes.find((candidate) => selected.has(candidate.id)) ?? null;
  if (!node) {
    const paths = snapshot?.nodes.filter((n) => n.kind !== "community") ?? [];
    return `<section class="os-code-inspector" data-testid="code-graph-detail">
      <h3>${escapeHtml(surface.state.repoId ?? "Repository")}</h3>
      <p>Open a directory or file to explore its symbols. Shift + Enter opens a symbol’s neighborhood.</p>
      <div class="os-neighbors">${paths.slice(0, 6).map((n) => `<button type="button" data-evidence-neighbor="${escapeAttr(n.id)}">${escapeHtml(n.label)} · ${escapeHtml(n.freshness)}${n.diagnostic_count ? ` · ${n.diagnostic_count} diagnostic${n.diagnostic_count === 1 ? "" : "s"}` : ""}</button>`).join("")}</div></section>`;
  }
  const detail = surface.symbolDetail ?? null;
  const deltaStatus = codeGraphNodeDeltaStatus(node.symbol_key, surface.state.diffOverlay);
  const deepLink = codeDeepLinkForNode(surface.state, node);
  const raw = surface.rawRecord ? JSON.stringify(detail ?? node, null, 2) : "";
  return `
    <section class="os-code-inspector" data-testid="code-graph-detail" data-code-freshness="${escapeAttr(node.freshness)}">
      <div class="os-kg-inspector-header">
        <div><h3>${escapeHtml(detail?.name ?? node.label)}</h3><span>${escapeHtml(detail?.kind ?? node.kind)}</span></div>
        ${deepLink ? `<button type="button" class="os-kg-copy-deeplink" data-code-copy-deeplink="${escapeAttr(deepLink)}">Copy deep link</button>` : ""}
      </div>
      <dl>
        <dt>Path</dt><dd>${escapeHtml(detail?.path_display ?? node.path_display ?? "—")}</dd>
        <dt>Language</dt><dd>${escapeHtml(detail?.language ?? node.language ?? "—")}</dd>
        <dt>Freshness</dt><dd data-code-freshness-badge="${escapeAttr(node.freshness)}">${escapeHtml(node.freshness)}${node.diagnostic_count > 0 ? ` · ${node.diagnostic_count} diagnostic${node.diagnostic_count === 1 ? "" : "s"}` : ""}</dd>
        <dt>Delta</dt><dd data-code-delta-status="${deltaStatus}">${escapeHtml(deltaStatus)}</dd>
        <dt>Signature</dt><dd>${escapeHtml(detail?.signature ?? node.signature ?? "—")}</dd>
        <dt>Container</dt><dd>${escapeHtml((detail?.container_chain ?? node.container_chain).join(" › ") || "—")}</dd>
      </dl>
      ${detail
        ? renderCodeDetailSections(detail)
        : node.kind === "symbol" && deltaStatus !== "removed" && !surface.detailError
          ? `<p data-testid="code-graph-detail-loading">Loading symbol detail…</p>`
          : renderCodeNodeFallback(node, surface.detailError)}
      ${renderCodeGraphSelectedTopology(surface, node.symbol_key)}
      ${evidenceNeighbors(snapshot, node.id)}
      ${detail ? renderCodeCrossGraphChips(detail) : ""}
      <button type="button" data-code-raw-toggle>${surface.rawRecord ? "Hide raw record" : "Show raw record"}</button>
      ${surface.rawRecord ? `<pre data-testid="code-graph-raw-record">${escapeHtml(raw)}</pre>` : ""}
    </section>
  `;
}

function renderCodeGraphSelectedTopology(surface: CodeGraphSurface, symbolKey: string | null | undefined): string {
  const overlay = surface.state.mode === "diff" && surface.state.diffOverlay
    ? normalizeCodeDiffOverlay(surface.state.diffOverlay)
    : null;
  if (!overlay || !symbolKey) return "";
  const edgeItems = overlay.edge_deltas.flatMap((delta) => {
    const sides = delta.status === "retargeted" ? [delta.before, delta.after] : [delta.after ?? delta.before];
    return sides.flatMap((side, index) => {
      if (!side || (side.source_symbol_key !== symbolKey && side.target_symbol_key !== symbolKey)) return [];
      const target = side.target_symbol_key ?? side.target_hint ?? "unresolved";
      const sideLabel = delta.status === "retargeted" ? ` ${index === 0 ? "before" : "after"}` : "";
      return [`<li><strong>${escapeHtml(delta.status)}${sideLabel}</strong> ${escapeHtml(side.kind)} → ${escapeHtml(target)} · confidence ${escapeHtml(side.confidence)}${side.unresolved ? " · unresolved" : ""}</li>`];
    });
  });
  const connectionItems = overlay.module_connection_deltas.filter((delta) => {
    return delta.source.includes(symbolKey) || delta.target.includes(symbolKey);
  }).map((delta) => `<li><strong>${escapeHtml(delta.status)}</strong> ${escapeHtml(delta.scope)} connection · ${escapeHtml(delta.source)} → ${escapeHtml(delta.target)}</li>`);
  const radiusItems = overlay.blast_radius.flatMap((entry) => {
    if (entry.symbol_key !== symbolKey) return [];
    return [
      ...entry.inbound.map((relationship) => `<li><strong>inbound</strong> ${escapeHtml(relationship.symbol_key ?? "unresolved")} · ${escapeHtml(relationship.path)} · ${escapeHtml(relationship.confidence)} · distance ${relationship.distance}</li>`),
      ...entry.outbound.map((relationship) => `<li><strong>outbound</strong> ${escapeHtml(relationship.symbol_key ?? "unresolved")} · ${escapeHtml(relationship.path)} · ${escapeHtml(relationship.confidence)} · distance ${relationship.distance}</li>`),
    ];
  });
  if (edgeItems.length === 0 && connectionItems.length === 0 && radiusItems.length === 0) return "";
  return `
    <section data-testid="code-graph-selected-topology">
      <h4>Topology details</h4>
      <ul>${[...edgeItems, ...connectionItems, ...radiusItems].join("")}</ul>
    </section>
  `;
}

function renderCodeNodeFallback(node: CodeGraphNode, detailError?: string | null): string {
  return `
    <h4>Record</h4>
    <dl>
      <dt>Kind</dt><dd>${escapeHtml(node.kind)}</dd>
      <dt>Path</dt><dd>${escapeHtml(node.path_display ?? "—")}</dd>
      <dt>Freshness</dt><dd>${escapeHtml(node.freshness)}</dd>
      <dt>Children</dt><dd>${node.metrics.out_degree}</dd>
    </dl>
    <p data-testid="code-graph-file-fallback">${detailError ? "Symbol detail unavailable; showing the graph record." : "No symbol detail is required for this record."}</p>
  `;
}

function renderCodeDetailSections(detail: CodeSymbolDetail): string {
  const diagnostics = detail.diagnostics.length > 0
    ? `<h4>Diagnostics</h4><ul>${detail.diagnostics.map((diagnostic) => `<li>${escapeHtml(diagnostic.severity)}: ${escapeHtml(diagnostic.message)}</li>`).join("")}</ul>`
    : `<p data-testid="code-graph-no-diagnostics">No diagnostics</p>`;
  return `
    <h4>Provenance</h4>
    <dl><dt>Content</dt><dd>${escapeHtml(detail.provenance.content_sha256)}</dd><dt>Parser</dt><dd>${escapeHtml(detail.provenance.parser_version)}</dd><dt>Query pack</dt><dd>${escapeHtml(detail.provenance.query_pack_version)}</dd></dl>
    <h4>Relationships</h4>
    <ul>${detail.edge_summary.map((edge) => `<li data-code-confidence="${escapeAttr(edge.confidence)}">${escapeHtml(edge.kind)} · ${escapeHtml(edge.confidence)} · ${edge.count}</li>`).join("") || "<li>None</li>"}</ul>
    ${diagnostics}
    ${detail.source_snippet ? `<h4>Source</h4><pre>${escapeHtml(detail.source_snippet.text)}</pre>` : ""}
  `;
}

function renderCodeCrossGraphChips(detail: CodeSymbolDetail): string {
  const issues = detail.related_issues ?? [];
  const concepts = detail.related_memory_concepts ?? [];
  const issueChips = issues.map((issue) => issue.freshness === "current"
    ? `<button type="button" class="os-cross-graph-chip" data-task-issue-key="${escapeAttr(issue.issue_key)}" data-testid="code-graph-issue-chip">${escapeHtml(issue.issue_key)}: ${escapeHtml(issue.title)}</button>`
    : `<span class="os-cross-graph-chip is-stale" data-testid="code-graph-issue-chip">${escapeHtml(issue.issue_key)}: ${escapeHtml(issue.title)} (stale)</span>`).join("");
  const memoryChips = concepts.map((concept) => {
    const link = formatMemoryDeepLink({ bundleId: concept.bundle_id, conceptId: concept.concept_id });
    return concept.freshness === "current"
      ? `<button type="button" class="os-cross-graph-chip" data-memory-deeplink="${escapeAttr(link)}" data-testid="code-graph-memory-chip">${escapeHtml(concept.title)}</button>`
      : `<span class="os-cross-graph-chip is-stale" data-testid="code-graph-memory-chip">${escapeHtml(concept.title)} (stale)</span>`;
  }).join("");
  return `
    <section class="os-cross-graph-links" data-testid="code-graph-cross-links">
      <h4>Related work</h4>
      ${issueChips || `<p>No related work items found.</p>`}
      <h4>Related memory</h4>
      ${memoryChips || `<p>No related memory concepts found.</p>`}
    </section>
  `;
}

function codeDeepLinkForNode(state: CodeGraphState, node: CodeGraphNode): string | null {
  try {
    const overlayOnly = Boolean(
      state.mode === "diff"
      && state.diffOverlay
      && node.symbol_key
      && !state.snapshot?.nodes.some((candidate) => candidate.symbol_key === node.symbol_key),
    );
    if (overlayOnly) return null;
    const filters = state.filters.deltaStatuses.length > 0
      ? { ...state.filters, deltaStatuses: [] }
      : state.filters;
    if (state.mode === "diff" && state.baseRevision && state.headRevision) {
      return formatCodeDeepLink({
        repoId: state.repoId ?? "",
        symbolKey: node.symbol_key,
        path: node.symbol_key ? null : node.path_display,
        baseRevision: state.baseRevision,
        headRevision: state.headRevision,
        depth: state.depth,
        filters,
        layoutSeed: state.layoutSeed,
      });
    }
    if (node.symbol_key) return codeDeepLinkForSymbol(state.repoId ?? "", node.symbol_key, { mode: "neighborhood", depth: state.depth, filters, layoutSeed: state.layoutSeed });
    if (node.path_display) return codeDeepLinkForFile(state.repoId ?? "", node.path_display, { mode: state.mode === "diff" ? "file" : state.mode, depth: state.depth, filters, layoutSeed: state.layoutSeed });
  } catch {
    return null;
  }
  return null;
}

/**
 * Drill trail: Atlas › area › concept. Each ancestor is a button that pops
 * the view back to that level; the current level renders as plain text.
 * Hidden entirely at the atlas level so the default view stays quiet.
 */
function renderBreadcrumb(surface: KnowledgeGraphSurface): string {
  const { snapshot, state } = surface;
  const communityId = state.filters.communities[0] ?? null;
  const community = communityId
    ? snapshot?.communities.find((candidate) => candidate.id === communityId) ?? null
    : null;
  const selected = new Set(state.selectedNodeIds);
  const node = snapshot?.nodes.find((candidate) => selected.has(candidate.id)) ?? null;
  if (!community && !node) return "";
  const crumbs: string[] = [
    `<button type="button" data-kg-crumb="atlas">Atlas</button>`,
  ];
  if (community) {
    crumbs.push(
      node
        ? `<button type="button" data-kg-crumb="community">${escapeHtml(community.label)}</button>`
        : `<span aria-current="location">${escapeHtml(community.label)}</span>`,
    );
  }
  if (node) {
    crumbs.push(`<span aria-current="location">${escapeHtml(node.label)}</span>`);
  }
  return `
    <nav class="os-kg-breadcrumb" data-testid="knowledge-graph-breadcrumb" aria-label="Knowledge Graph drill path">
      ${crumbs.join(`<span class="os-kg-crumb-sep" aria-hidden="true">&rsaquo;</span>`)}
    </nav>
  `;
}

// ─── Renderer state ─────────────────────────────────────────────────────────

interface RendererState {
  options: KnowledgeGraphMountOptions;
  camera: GraphCameraState;
  goal: GraphCameraState;
  hoveredNodeId: string | null;
  pointer: {
    mode: "idle" | "pan" | "drag-node";
    nodeId: string | null;
    lastX: number;
    lastY: number;
    moved: boolean;
  };
  rafHandle: number | ReturnType<typeof setTimeout> | null;
  rafKind: "animation-frame" | "timeout";
  lastFrameAt: number;
  animating: boolean;
  observer?: ResizeObserver;
  darkTheme?: MediaQueryList;
  stopThemeListener?: () => void;
  reducedMotion: boolean;
  canvasSize: { width: number; height: number; cssWidth: number; cssHeight: number };
  lastScene: GraphScene | null;
  layoutIdentity: string | null;
}

const rendererStates = new WeakMap<HTMLCanvasElement, RendererState>();
const mountedCanvases = new WeakMap<HTMLElement, HTMLCanvasElement>();

export function mountKnowledgeGraphRenderer(
  root: HTMLElement,
  options: KnowledgeGraphMountOptions,
): void {
  mountGraphRenderer(root, options, "knowledge-graph-canvas");
}

export function mountCodeGraphRenderer(
  root: HTMLElement,
  options: KnowledgeGraphMountOptions,
): void {
  mountGraphRenderer(root, options, "code-graph-canvas");
}

function mountGraphRenderer(
  root: HTMLElement,
  options: KnowledgeGraphMountOptions,
  canvasTestId: "knowledge-graph-canvas" | "code-graph-canvas",
): void {
  const canvas = root.querySelector<HTMLCanvasElement>(`[data-testid='${canvasTestId}']`);
  const previous = mountedCanvases.get(root);
  if (previous && previous !== canvas) disposeKnowledgeGraphCanvas(previous);
  if (!canvas) { mountedCanvases.delete(root); return; }
  mountedCanvases.set(root, canvas);
  if (!options.snapshot || !options.layout) {
    // The morphing render preserves the canvas node, so without drawable
    // data the previous mount's bitmap and handlers would otherwise stay
    // live and interactive against a stale layout. Always detach the
    // interaction handlers and clear the label/tooltip overlays (they are
    // positioned against the old layout and remain clickable otherwise);
    // drop the bitmap too once the snapshot itself is gone (bundle
    // switch/reset). During a pure re-layout the snapshot is still present
    // and keeping the bitmap avoids a blank flash.
    detachCanvasHandlers(canvas);
    disposeKnowledgeGraphCanvas(canvas);
    clearOverlayContainer(root);
    if (!options.snapshot) {
      canvas.width = canvas.width || 1;
      canvas.dataset.nonblank = "false";
    }
    return;
  }

  const stage = canvas.closest<HTMLElement>("[data-kg-stage]");
  const viewport = canvasViewport(stage);
  const layoutIdentity = `${options.layout.kind}:${options.layout.width}:${options.layout.height}:${options.layout.generatedAt}`;
  let state = rendererStates.get(canvas);
  if (!state) {
    const camera = options.view.camera ?? defaultCameraForLayout(options.layout, viewport);
    state = {
      options,
      camera,
      goal: camera,
      hoveredNodeId: null,
      pointer: { mode: "idle", nodeId: null, lastX: 0, lastY: 0, moved: false },
      rafHandle: null,
      rafKind: "animation-frame",
      lastFrameAt: 0,
      animating: false,
      reducedMotion: prefersReducedMotion(),
      canvasSize: { width: 0, height: 0, cssWidth: 0, cssHeight: 0 },
      lastScene: null,
      layoutIdentity,
    };
    rendererStates.set(canvas, state);
    const theme = canvas.ownerDocument.defaultView?.matchMedia?.("(prefers-color-scheme: dark)");
    if (theme) {
      const repaint = () => {
        const current = rendererStates.get(canvas);
        if (current?.options.layout) drawFrame(canvas, root, stage, current);
      };
      state.darkTheme = theme;
      theme.addEventListener?.("change", repaint);
      state.stopThemeListener = () => theme.removeEventListener?.("change", repaint);
    }
    if (stage && typeof ResizeObserver !== "undefined") {
      state.observer = new ResizeObserver(() => {
        if (!root.contains(canvas)) {
          disposeKnowledgeGraphCanvas(canvas);
          return;
        }
        const current = rendererStates.get(canvas);
        if (current?.options.layout) drawFrame(canvas, root, stage, current);
      });
      state.observer.observe(stage);
    }
  } else {
    state.options = options;
    if (options.view.camera) {
      state.camera = options.view.camera;
      if (!state.animating) state.goal = options.view.camera;
    }
    if (state.layoutIdentity !== layoutIdentity) {
      state.layoutIdentity = layoutIdentity;
      state.hoveredNodeId = null;
      // A new layout means the content genuinely changed (identical
      // snapshots no longer trigger relayouts): mode switches, bundle
      // switches, and resize relayouts all reposition nodes, so glide the
      // camera toward framing the new layout instead of keeping a view
      // that may point entirely off-frame.
      state.goal = defaultCameraForLayout(options.layout, viewport);
    }
  }
  options.view.camera = state.camera;

  attachCanvasHandlers(canvas, root, stage, state);
  const move = (action: string) => {
    const current = rendererStates.get(canvas);
    if (!current?.options.layout) return;
    current.goal = action === "fit"
      ? defaultCameraForLayout(current.options.layout, canvasViewport(stage))
      : dollyCamera(current.goal, action === "in" ? 0.76 : 1 / 0.76);
    startAnimation(canvas, root, stage, current);
  };
  stage?.querySelectorAll<HTMLButtonElement>("[data-camera]").forEach((control) => {
    control.onclick = () => move(control.dataset.camera!);
  });
  canvas.onkeydown = (event) => {
    if (event.target !== canvas) return;
    const action = ({ "+": "in", "=": "in", "-": "out", "0": "fit" } as Record<string, string>)[event.key];
    if (action) { event.preventDefault(); move(action); }
  };
  if (cameraDiffers(state.camera, state.goal)) {
    startAnimation(canvas, root, stage, state);
  } else {
    drawFrame(canvas, root, stage, state);
  }
  bindListNavigation(root, options);
}

function cameraDiffers(a: GraphCameraState, b: GraphCameraState): boolean {
  return a.targetX !== b.targetX
    || a.targetY !== b.targetY
    || a.targetZ !== b.targetZ
    || a.distance !== b.distance
    || a.yaw !== b.yaw
    || a.pitch !== b.pitch;
}

export function disposeKnowledgeGraphRenderer(root: ParentNode): void {
  disposeGraphRenderers(root, "knowledge-graph-canvas");
}

export function disposeCodeGraphRenderer(root: ParentNode): void {
  disposeGraphRenderers(root, "code-graph-canvas");
}

function disposeGraphRenderers(
  root: ParentNode,
  canvasTestId: "knowledge-graph-canvas" | "code-graph-canvas",
): void {
  root.querySelectorAll<HTMLCanvasElement>(`[data-testid='${canvasTestId}']`).forEach((canvas) => {
    disposeKnowledgeGraphCanvas(canvas);
  });
}

export function disposeKnowledgeGraphCanvas(canvas: HTMLCanvasElement): void {
  const state = rendererStates.get(canvas);
  if (state?.rafHandle !== null && state?.rafHandle !== undefined) {
    if (state.rafKind === "animation-frame" && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(state.rafHandle as number);
    } else {
      clearTimeout(state.rafHandle as ReturnType<typeof setTimeout>);
    }
    state.rafHandle = null;
  }
  rendererStates.delete(canvas);
  disposeGraphHtml(canvas);
  state?.observer?.disconnect();
  state?.stopThemeListener?.();
  detachCanvasHandlers(canvas);
}

// ─── Interaction ────────────────────────────────────────────────────────────

function canvasPointFromEvent(
  canvas: HTMLCanvasElement,
  event: MouseEvent,
): { x: number; y: number } {
  // offsetX/offsetY are relative to the event *target*, which may be an
  // overlay label the pointer is passing over (events bubble to the canvas
  // handlers) — always resolve against the canvas box instead.
  const rect = canvas.getBoundingClientRect();
  return { x: event.clientX - rect.left, y: event.clientY - rect.top };
}

function detachCanvasHandlers(canvas: HTMLCanvasElement): void {
  canvas.onwheel = null;
  canvas.onpointerdown = null;
  canvas.onpointermove = null;
  canvas.onpointerup = null;
  canvas.onpointerleave = null;
  canvas.onpointercancel = null;
  canvas.onlostpointercapture = null;
  canvas.ondblclick = null;
  canvas.onkeydown = null;
  canvas.oncontextmenu = null;
}

function attachCanvasHandlers(
  canvas: HTMLCanvasElement,
  root: HTMLElement,
  stage: HTMLElement | null,
  state: RendererState,
): void {
  canvas.oncontextmenu = (event) => {
    event.preventDefault();
  };
  canvas.onwheel = (event) => {
    event.preventDefault();
    const viewport = canvasViewport(stage);
    const factor = event.deltaY < 0 ? 0.88 : 1.14;
    const point = canvasPointFromEvent(canvas, event);
    state.goal = dollyCamera(state.goal, factor, {
      viewport,
      screenX: point.x,
      screenY: point.y,
    });
    startAnimation(canvas, root, stage, state);
  };
  const touches = new Map<number, { x: number; y: number }>();
  canvas.style.touchAction = "none";
  const resetPointer = () => {
    state.pointer = { mode: "idle", nodeId: null, lastX: 0, lastY: 0, moved: false };
    delete canvas.dataset.kgPointer;
    canvas.style.cursor = "grab";
  };
  canvas.onpointercancel = () => { touches.clear(); resetPointer(); };
  canvas.onlostpointercapture = (event) => {
    if (touches.delete(event.pointerId)) resetPointer();
  };
  canvas.onpointerdown = (event) => {
    if (event.target && event.target !== canvas) return;
    try {
      canvas.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is an enhancement (keeps drags alive outside the
      // canvas); synthetic pointers in tests have no capturable id.
    }
    const viewport = canvasViewport(stage);
    const scene = state.lastScene ?? rebuildScene(state, viewport);
    const point = canvasPointFromEvent(canvas, event);
    if (event.pointerType === "touch") {
      touches.set(event.pointerId, point);
      if (touches.size > 1) {
        state.pointer.moved = true;
        state.pointer.mode = "pan";
        state.pointer.nodeId = null;
        canvas.dataset.kgPointer = "pinch";
        return;
      }
    }
    const nodeId = event.button === 0 && !event.altKey && !event.metaKey
      ? hitTestScene(scene, point.x, point.y)
      : null;
    state.pointer = {
      mode: nodeId
        ? "drag-node"
        : "pan",
      nodeId,
      lastX: event.clientX,
      lastY: event.clientY,
      moved: false,
    };
    canvas.dataset.kgPointer = state.pointer.mode;
  };
  canvas.onpointermove = (event) => {
    if (event.target && event.target !== canvas) return;
    const viewport = canvasViewport(stage);
    if (event.pointerType === "touch") {
      const previous = touches.get(event.pointerId);
      if (!previous) return;
      const point = canvasPointFromEvent(canvas, event);
      touches.set(event.pointerId, point);
      if (touches.size >= 2) {
        const other = Array.from(touches).find(([id]) => id !== event.pointerId)?.[1];
        if (!other || touches.size > 2) return;
        const distance = (p: typeof point) => Math.max(1, Math.hypot(p.x - other.x, p.y - other.y));
        const camera = dollyCamera(state.camera, distance(previous) / distance(point), {
          viewport, screenX: (previous.x + other.x) / 2, screenY: (previous.y + other.y) / 2,
        });
        state.camera = panCamera(camera, viewport, (point.x - previous.x) / 2, (point.y - previous.y) / 2);
        state.options.view.camera = state.goal = state.camera;
        drawFrame(canvas, root, stage, state);
        return;
      }
    }
    if (state.pointer.mode === "idle") {
      const scene = state.lastScene ?? rebuildScene(state, viewport);
      const point = canvasPointFromEvent(canvas, event);
      const nodeId = hitTestScene(scene, point.x, point.y);
      if (nodeId !== state.hoveredNodeId) {
        state.hoveredNodeId = nodeId;
        drawFrame(canvas, root, stage, state);
      }
      canvas.style.cursor = nodeId || drillableHullAt(scene, point.x, point.y) ? "pointer" : "grab";
      return;
    }
    const deltaX = event.clientX - state.pointer.lastX;
    const deltaY = event.clientY - state.pointer.lastY;
    if (Math.abs(deltaX) + Math.abs(deltaY) > 2) state.pointer.moved = true;
    state.pointer.lastX = event.clientX;
    state.pointer.lastY = event.clientY;
    if (state.pointer.mode === "pan") {
      state.camera = panCamera(state.camera, viewport, deltaX, deltaY);
      state.goal = state.camera;
    } else if (state.pointer.mode === "drag-node" && state.pointer.nodeId && state.options.layout) {
      const worldNode = worldNodesFor(state.options.layout, state.options.view.overrides)
        .find((node) => node.nodeId === state.pointer.nodeId);
      if (worldNode) {
        const dragPoint = canvasPointFromEvent(canvas, event);
        const dropped = unprojectToPlaneThroughPoint(
          state.camera,
          viewport,
          dragPoint.x,
          dragPoint.y,
          worldNode,
        );
        if (dropped) {
          state.options.view.overrides.set(state.pointer.nodeId, {
            ...worldToLayout(state.options.layout, dropped),
            z: dropped.z,
          });
        }
      }
    }
    state.options.view.camera = state.camera;
    drawFrame(canvas, root, stage, state);
  };
  canvas.onpointerup = (event) => {
    if (event.target && event.target !== canvas) return;
    try {
      canvas.releasePointerCapture(event.pointerId);
    } catch {
      // Matching guard for synthetic pointers; see onpointerdown.
    }
    if (event.pointerType === "touch") {
      if (!touches.delete(event.pointerId)) return;
      const remaining = touches.values().next().value;
      if (remaining) {
        const rect = canvas.getBoundingClientRect();
        state.pointer = { mode: "pan", moved: true, nodeId: null,
          lastX: rect.left + remaining.x, lastY: rect.top + remaining.y };
        canvas.dataset.kgPointer = "pan";
        return;
      }
    }
    const { mode, nodeId, moved } = state.pointer;
    resetPointer();
    if (!moved && mode === "drag-node" && nodeId) {
      state.options.onSelect(nodeId);
      return;
    }
    if (!moved && mode === "pan") {
      // A stationary click on an area cloud drills into that community; the
      // same gesture with movement stays a pan.
      const viewport = canvasViewport(stage);
      const scene = state.lastScene ?? rebuildScene(state, viewport);
      const point = canvasPointFromEvent(canvas, event);
      const hull = drillableHullAt(scene, point.x, point.y);
      if (hull) state.options.onSelectArea?.(hull.areaId);
    }
  };
  canvas.onpointerleave = () => {
    if (state.hoveredNodeId !== null && state.pointer.mode === "idle") {
      state.hoveredNodeId = null;
      drawFrame(canvas, root, stage, state);
    }
  };
  canvas.ondblclick = (event) => {
    if (event.target && event.target !== canvas) return;
    event.preventDefault();
    const viewport = canvasViewport(stage);
    const scene = state.lastScene ?? rebuildScene(state, viewport);
    const layout = state.options.layout;
    if (!layout) return;
    const worldNodes = worldNodesFor(layout, state.options.view.overrides);
    const point = canvasPointFromEvent(canvas, event);
    const nodeId = hitTestScene(scene, point.x, point.y);
    if (nodeId) {
      // Frame the node and its direct neighborhood.
      const neighborhood = new Set([nodeId]);
      for (const edge of layout.edges) {
        if (edge.sourceId === nodeId) neighborhood.add(edge.targetId);
        if (edge.targetId === nodeId) neighborhood.add(edge.sourceId);
      }
      const points = worldNodes.filter((node) => neighborhood.has(node.nodeId));
      state.goal = frameWorldPoints(points, viewport, state.camera, 1.35);
      startAnimation(canvas, root, stage, state);
      state.options.onFocus(nodeId);
      return;
    }
    const hull = hitTestHull(scene, point.x, point.y);
    if (hull) {
      const members = new Set(
        state.options.snapshot?.communities.find((community) => community.id === hull.areaId)?.node_ids ?? [],
      );
      const points = worldNodes.filter((node) => members.has(node.nodeId));
      if (points.length > 0) {
        state.goal = frameWorldPoints(points, viewport, state.camera, 1.25);
        startAnimation(canvas, root, stage, state);
        return;
      }
    }
    state.goal = defaultCameraForLayout(layout, viewport);
    startAnimation(canvas, root, stage, state);
  };
}

/**
 * Hull under the cursor, but only while the view is zoomed out enough that
 * areas read as navigable clouds (their titles are visible). Zoomed in, the
 * hulls still exist underneath every node and a background click should not
 * yank the operator into a different community.
 */
function drillableHullAt(scene: GraphScene, x: number, y: number): { areaId: string } | null {
  const hull = hitTestHull(scene, x, y);
  return hull && hull.labelAlpha > 0.05 ? hull : null;
}

/** The subset of mount callbacks the node list/labels need. */
export interface KnowledgeGraphListOptions {
  onSelect(nodeId: string): void;
  onFocus(nodeId: string): void;
}

/**
 * Bind click/keyboard/focus behavior for every node button under `root`
 * (overlay labels and the entity-list column alike). Handler properties
 * (not addEventListener) so re-binding after every render stays idempotent:
 * the DOM morph preserves these buttons across renders, and stacked
 * listeners would fire once per past render.
 */
export function bindKnowledgeGraphListNavigation(root: HTMLElement, options: KnowledgeGraphListOptions): void {
  root.querySelectorAll<HTMLElement>("[data-kg-node-id]").forEach((button) => {
    bindNodeButton(root, button, options);
    markTruncatedListLabel(button);
  });
}

/**
 * Entity-list rows ellipsize long names; flag the ones that actually
 * overflow so CSS can surface the full name in an instant (no-delay)
 * hover tooltip. `title` is kept in sync as the assistive/native fallback.
 */
function markTruncatedListLabel(button: HTMLElement): void {
  if (!button.closest(".os-kg-list")) return;
  const label = button.textContent ?? "";
  if (button.scrollWidth > button.clientWidth && label) {
    button.dataset.kgOverflow = label;
    button.title = label;
  } else {
    delete button.dataset.kgOverflow;
    button.removeAttribute("title");
  }
}

const bindListNavigation = bindKnowledgeGraphListNavigation;

function bindNodeButton(root: HTMLElement, button: HTMLElement, options: KnowledgeGraphListOptions): void {
  button.onclick = () => {
    const nodeId = button.dataset.kgNodeId;
    if (nodeId) options.onSelect(nodeId);
  };
  button.onkeydown = (event) => {
    if (event.key === "Enter" && event.shiftKey && button.dataset.kgNodeId) {
      event.preventDefault();
      options.onFocus(button.dataset.kgNodeId);
      return;
    }
    const direction = graphListNavigationDirection(event.key);
    if (!direction) return;
    const buttons = Array.from(root.querySelectorAll<HTMLElement>(".os-kg-list [data-kg-node-id]"));
    const index = buttons.indexOf(button);
    if (index < 0) return;
    event.preventDefault();
    const nextIndex = direction === "first"
      ? 0
      : direction === "last"
        ? buttons.length - 1
        : (index + direction + buttons.length) % buttons.length;
    buttons[nextIndex]?.focus();
  };
  button.ondblclick = () => {
    if (button.dataset.kgNodeId) options.onFocus(button.dataset.kgNodeId);
  };
}

// ─── Frame pipeline ─────────────────────────────────────────────────────────

function startAnimation(
  canvas: HTMLCanvasElement,
  root: HTMLElement,
  stage: HTMLElement | null,
  state: RendererState,
): void {
  if (state.reducedMotion) {
    state.camera = state.goal;
    state.options.view.camera = state.camera;
    drawFrame(canvas, root, stage, state);
    return;
  }
  state.animating = true;
  if (state.rafHandle !== null) return;
  state.lastFrameAt = now();
  const step = () => {
    state.rafHandle = null;
    if (!canvas.isConnected) return;
    const at = now();
    const deltaSeconds = Math.min(0.1, (at - state.lastFrameAt) / 1000);
    state.lastFrameAt = at;
    const advanced = advanceCameraToward(state.camera, state.goal, deltaSeconds);
    state.camera = advanced.camera;
    state.options.view.camera = state.camera;
    drawFrame(canvas, root, stage, state);
    if (!advanced.done) {
      schedule();
    } else {
      state.animating = false;
    }
  };
  const schedule = () => {
    if (typeof requestAnimationFrame === "function") {
      state.rafKind = "animation-frame";
      state.rafHandle = requestAnimationFrame(step);
    } else {
      state.rafKind = "timeout";
      state.rafHandle = setTimeout(step, 16);
    }
  };
  schedule();
}

function rebuildScene(state: RendererState, viewport: SceneViewport): GraphScene {
  const scene = buildGraphScene({
    layout: state.options.layout!,
    communities: state.options.snapshot?.communities ?? [],
    camera: state.camera,
    viewport,
    overrides: state.options.view.overrides,
    selectedNodeIds: state.options.selectedNodeIds,
    hoveredNodeId: state.hoveredNodeId,
    matches: state.options.matches,
    nodeStyle: state.options.nodeStyle,
    edgeStyle: state.options.edgeStyle,
  });
  state.lastScene = scene;
  return scene;
}

function drawFrame(
  canvas: HTMLCanvasElement,
  root: HTMLElement,
  stage: HTMLElement | null,
  state: RendererState,
): void {
  if (!root.contains(canvas) || rendererStates.get(canvas) !== state) return;
  const viewport = canvasViewport(stage);
  state.canvasSize = resizeCanvasIfNeeded(canvas, viewport, state.canvasSize);
  const scene = rebuildScene(state, viewport);
  const paint = () => {
    drawCanvas2d(canvas, scene, canvas.dataset.testid === "code-graph-canvas" || !!state.darkTheme?.matches);
    canvas.dataset.nonblank = scene.nodes.length ? "true" : "false";
  };
  const host = overlayContainer(stage ?? root);
  if (host) {
    const labels: GraphLabel[] = [];
    const titles = new Set<string>();
    const smallMap = (scene.nodes.length <= 18 || scene.hulls.length === 1) && !state.options.matches;
    for (const hull of smallMap || state.options.matches ? [] : scene.hulls) {
      if (hull.labelAlpha <= 0.05 || !state.options.onSelectArea) continue;
      const group = state.options.snapshot?.communities.find(c => c.id === hull.areaId);
      const count = group?.concept_count || group?.node_ids.length || 0;
      titles.add(hull.label);
      labels.push({
        key: `area:${hull.areaId}`, area: hull.areaId, color: hull.color,
        text: `${hull.label}  ·  ${count}`,
        x: hull.labelX, y: hull.labelY, opacity: hull.labelAlpha, priority: 3,
        select: () => state.options.onSelectArea?.(hull.areaId),
      });
    }
    for (const node of scene.nodes) {
      const opacity = smallMap && !scene.hoveredNodeId ? 1 : node.labelAlpha;
      if (opacity <= 0.05) continue;
      const selected = node.emphasis === "selected";
      const hovered = node.emphasis === "hovered";
      if (titles.has(node.labelText) && !selected && !hovered) continue;
      labels.push({
        key: `node:${node.nodeId}`, node: node.nodeId, text: node.labelText,
        x: node.x, y: node.y + node.screenRadius + 5, opacity,
        priority: selected ? 6 : hovered ? 5 : node.emphasis === "neighbor" ? 4 : Math.min(2, node.screenRadius / 10),
        freshness: node.freshnessLabel, selected, hovered,
        select: () => state.options.onSelect(node.nodeId),
        explore: () => state.options.onFocus(node.nodeId),
      });
    }
    graphHtml(canvas, host).update(labels, viewport.width, viewport.height, paint);
    syncTooltip(host, state, scene);
  } else paint();
  canvas.dataset.reducedMotion = state.reducedMotion ? "true" : "false";
  // Debug/E2E handle: the last drawn scene, camera, and viewport.
  (canvas as HTMLCanvasElement & { __kgDebug?: unknown }).__kgDebug = {
    camera: state.camera,
    viewport,
    nodes: scene.nodes.length,
    scene,
  };
}

// ─── HTML overlay: labels, area titles, tooltip ─────────────────────────────

function overlayContainer(root: HTMLElement): HTMLElement | null {
  return root.querySelector<HTMLElement>("[data-kg-labels]");
}

function clearOverlayContainer(root: ParentNode): void {
  const container = (root as HTMLElement).querySelector?.<HTMLElement>("[data-kg-labels]");
  container?.replaceChildren();
}

function syncTooltip(
  container: HTMLElement,
  state: RendererState,
  scene: GraphScene,
): HTMLElement | null {
  const hovered = scene.hoveredNodeId
    ? scene.nodes.find((node) => node.nodeId === scene.hoveredNodeId)
    : null;
  let tooltip = container.querySelector<HTMLElement>("[data-kg-tooltip]");
  if (!hovered) {
    tooltip?.remove();
    return null;
  }
  const document = container.ownerDocument;
  if (!tooltip) {
    tooltip = document.createElement("div");
    tooltip.className = "os-kg-tooltip";
    tooltip.dataset.kgTooltip = "true";
    tooltip.setAttribute("role", "status");
    container.appendChild(tooltip);
  }
  const snapshotNode = state.options.snapshot?.nodes.find((node) => node.id === hovered.nodeId);
  const areas = state.options.snapshot?.communities
    .filter((community) => community.node_ids.includes(hovered.nodeId))
    .map((community) => community.label)
    ?? [];
  const degree = (snapshotNode?.metrics?.indegree ?? 0) + (snapshotNode?.metrics?.outdegree ?? 0);
  tooltip.innerHTML = `
    <strong>${escapeHtml(hovered.labelText)}</strong>
    <span>${escapeHtml(snapshotNode?.kind ?? "node")}${degree ? ` &middot; ${degree} links` : ""}</span>
    ${areas.length > 0 ? `<em>${escapeHtml(areas.join(" · "))}</em>` : ""}
  `;
  positionTooltip(tooltip, hovered.x, hovered.y - hovered.screenRadius - 10);
  return tooltip;
}

function positionTooltip(tooltip: HTMLElement, x: number, y: number): void {
  tooltip.style.left = `${x.toFixed(1)}px`;
  tooltip.style.top = `${Math.max(8, y).toFixed(1)}px`;
}

function drawCanvas2d(canvas: HTMLCanvasElement, scene: GraphScene, dark: boolean): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const ratio = canvas.width / Number.parseFloat(canvas.style.width || String(canvas.width));
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.fillStyle = dark ? darkGraphSurfaceColor : lightGraphSurfaceColor;
  ctx.fillRect(0, 0, canvas.width, canvas.height);

  for (const hull of scene.hulls) {
    if (hull.outline.length < 3) continue;
    ctx.beginPath();
    ctx.moveTo(hull.outline[0].x, hull.outline[0].y);
    for (const point of hull.outline.slice(1)) ctx.lineTo(point.x, point.y);
    ctx.closePath();
    ctx.globalAlpha = Math.min(1, hull.alpha * (dark ? 2.2 : 1));
    ctx.fillStyle = hull.color;
    ctx.fill();
    ctx.globalAlpha = Math.min(1, hull.alpha * (dark ? 4 : 2));
    ctx.lineWidth = 1.5;
    ctx.strokeStyle = hull.color;
    ctx.stroke();
  }

  ctx.lineWidth = 1;
  for (const edge of scene.edges) {
    ctx.globalAlpha = Math.min(1, edge.alpha * (dark ? 2 : 1));
    ctx.strokeStyle = edge.color;
    ctx.lineWidth = edge.emphasized ? 1.6 : 1;
    ctx.setLineDash?.(edge.lineStyle === "dashed" ? [8, 5] : edge.lineStyle === "dotted" ? [2, 4] : []);
    ctx.beginPath();
    ctx.moveTo(edge.x1, edge.y1);
    const dx = edge.x2 - edge.x1, dy = edge.y2 - edge.y1;
    const bend = Math.min(0.11, 35 / Math.max(1, Math.hypot(dx, dy)));
    if (ctx.quadraticCurveTo) ctx.quadraticCurveTo(
      (edge.x1 + edge.x2) / 2 - dy * bend, (edge.y1 + edge.y2) / 2 + dx * bend, edge.x2, edge.y2,
    );
    else ctx.lineTo(edge.x2, edge.y2);
    ctx.stroke();
  }

  for (const node of scene.nodes) {
    const emphasized = node.emphasis === "hovered" || node.emphasis === "selected";
    if (emphasized) {
      ctx.setLineDash?.([]);
      ctx.globalAlpha = 0.2;
      ctx.beginPath();
      ctx.arc(node.x, node.y, node.screenRadius * 1.35 + 6, 0, Math.PI * 2);
      ctx.fillStyle = nodeEmphasisColor;
      ctx.fill();
    }
    ctx.globalAlpha = node.alpha;
    ctx.beginPath();
    ctx.fillStyle = emphasized ? nodeEmphasisColor : node.color;
    ctx.arc(node.x, node.y, emphasized ? node.screenRadius * 1.3 : node.screenRadius, 0, Math.PI * 2);
    ctx.fill();
    ctx.lineWidth = emphasized ? 2.4 : 1.4;
    ctx.strokeStyle = "#ffffff";
    ctx.setLineDash?.(node.borderStyle === "dashed" ? [5, 3] : node.borderStyle === "dotted" ? [1, 3] : []);
    ctx.stroke();
  }
  ctx.setLineDash?.([]);
  ctx.globalAlpha = 1;
}

// ─── Shared helpers ─────────────────────────────────────────────────────────

function resizeCanvasIfNeeded(
  canvas: HTMLCanvasElement,
  viewport: { width: number; height: number; ratio: number },
  previous: { width: number; height: number; cssWidth: number; cssHeight: number },
): { width: number; height: number; cssWidth: number; cssHeight: number } {
  const width = Math.floor(viewport.width * viewport.ratio);
  const height = Math.floor(viewport.height * viewport.ratio);
  if (
    previous.width === width
    && previous.height === height
    && previous.cssWidth === viewport.width
    && previous.cssHeight === viewport.height
  ) {
    return previous;
  }
  canvas.width = width;
  canvas.height = height;
  canvas.style.width = `${viewport.width}px`;
  canvas.style.height = `${viewport.height}px`;
  return { width, height, cssWidth: viewport.width, cssHeight: viewport.height };
}

function renderStatus(state: GraphState): string {
  const { layoutError: error, layoutStatus: status } = state;
  if (status === "failed") {
    return `<span class="os-kg-status os-kg-status-failed" data-testid="knowledge-graph-status">Graph unavailable${error ? `: ${escapeHtml(error)}` : ""}</span>`;
  }
  if (state.freshnessStatus === "stale") {
    return `<span class="os-kg-status os-kg-status-stale" data-testid="knowledge-graph-status">Graph stale: ${escapeHtml(state.staleBundleIds.join(", ") || "pending refresh")}</span>`;
  }
  if (state.freshnessStatus === "warning") {
    return `<span class="os-kg-status os-kg-status-warning" data-testid="knowledge-graph-status">Graph warnings: ${escapeHtml(state.warningBundleIds.join(", ") || "review graph metrics")}</span>`;
  }
  if (status === "loading" || status === "stabilizing") {
    return `<span class="os-kg-status" data-testid="knowledge-graph-status">Stabilizing</span>`;
  }
  if (status === "ready") return `<span class="os-kg-status" data-testid="knowledge-graph-status">Ready</span>`;
  return `<span class="os-kg-status" data-testid="knowledge-graph-status">Idle</span>`;
}

/**
 * Inspector card for the selected node: metadata, frontmatter chips, and the
 * concept's memory capsule. Rendered in the lower-right workspace column so
 * the graph stage and capsule content share the fold.
 */
export function renderKnowledgeGraphInspector(surface: KnowledgeGraphSurface): string {
  const { snapshot, state } = surface;
  const selected = new Set(state.selectedNodeIds);
  const node = snapshot?.nodes.find((candidate) => selected.has(candidate.id)) ?? null;
  if (!node) {
    const groups = [...(snapshot?.communities ?? [])].sort((a, b) => b.concept_count - a.concept_count);
    return `<section class="os-kg-inspector" data-testid="knowledge-graph-inspector">
      <h3>Explore by area</h3>
      <p>Pick an area to see its records. Select a record for evidence, or use Shift + Enter to see its neighbors.</p>
      <div class="os-neighbors">${groups.slice(0, 8).map((area) => `<button type="button" data-browse-area="${escapeAttr(area.id)}">${escapeHtml(area.label)} · ${area.concept_count}</button>`).join("")}</div>
      </section>`;
  }
  const community = node.metrics?.community_id
    ? snapshot?.communities.find((candidate) => candidate.id === node.metrics.community_id)?.label ?? node.metrics.community_id
    : "None";
  const deepLink = snapshot ? memoryDeepLinkForGraphNode(snapshot.bundle_id, node) : null;
  const deepLinkButton = deepLink
    ? `<button type="button" class="os-kg-copy-deeplink" data-kg-copy-deeplink="${escapeAttr(deepLink)}" data-testid="knowledge-graph-copy-deeplink" title="Copy a deep link to this capsule">Copy deep link</button>`
    : "";
  return `
    <section class="os-kg-inspector" data-testid="knowledge-graph-inspector">
      <div class="os-kg-inspector-header">
        <h3>${escapeHtml(node.label)}</h3>
        ${deepLinkButton}
      </div>
      <dl>
        <dt>Kind</dt><dd>${escapeHtml(node.kind)}</dd>
        <dt>Visibility</dt><dd>${escapeHtml(node.visibility ?? "unknown")}</dd>
        <dt>Community</dt><dd>${escapeHtml(community)}</dd>
        <dt>Tags</dt><dd>${escapeHtml(node.tags.join(", ") || "None")}</dd>
      </dl>
      ${node.body_preview && !node.concept_id ? `<p>${escapeHtml(node.body_preview)}</p>` : ""}
      ${evidenceNeighbors(snapshot, node.id)}
      ${renderCapsule(node, surface)}
    </section>
  `;
}

/**
 * Capsule pane inside the inspector: the concept's memory capsule fetched
 * from the concept-detail endpoint. Non-concept nodes have no capsule; for
 * concepts the pane moves through loading → detail (or error with retry).
 */
function renderCapsule(node: MemoryGraphNode, surface: KnowledgeGraphSurface): string {
  if (node.kind !== "concept" || !node.concept_id) return "";
  if (surface.conceptDetailError) {
    return `
      <div class="os-kg-capsule" data-testid="knowledge-graph-capsule">
        <p class="os-kg-capsule-error" data-testid="knowledge-graph-capsule-error">Capsule unavailable: ${escapeHtml(surface.conceptDetailError)}</p>
        <button type="button" data-kg-capsule-retry data-testid="knowledge-graph-capsule-retry">Retry</button>
      </div>
    `;
  }
  const detail = surface.conceptDetail ?? null;
  if (!detail || detail.concept_id !== node.concept_id) {
    return `<div class="os-kg-capsule" data-testid="knowledge-graph-capsule"><p data-testid="knowledge-graph-capsule-loading">Loading capsule&hellip;</p></div>`;
  }
  const frontmatter = { ...detail.frontmatter_view.primary, ...detail.frontmatter_view.opensymphony };
  const chips = Object.entries(frontmatter)
    .filter(([key, value]) => key !== "title" && isChipValue(value))
    .slice(0, 8)
    .map(([key, value]) => `<span class="os-kg-chip">${escapeHtml(key)}: ${escapeHtml(chipText(value))}</span>`)
    .join("");
  const links = detail.links.length > 0
    ? `
      <h4>Linked concepts</h4>
      <ul class="os-kg-capsule-links">
        ${detail.links.map((link) => `
          <li><button type="button" class="os-kg-capsule-link" data-kg-link-target="${escapeAttr(link.target)}">${escapeHtml(link.label ?? link.target)}</button></li>
        `).join("")}
      </ul>
    `
    : "";
  const citations = detail.citations.length > 0
    ? `
      <h4>Citations</h4>
      <ul class="os-kg-capsule-links" data-testid="knowledge-graph-capsule-citations">
        ${detail.citations.map((citation) => `
          <li>${citation.target.startsWith(codeDeepLinkPrefix)
            ? `<button type="button" class="os-kg-capsule-link" data-code-deeplink="${escapeAttr(citation.target)}">${escapeHtml(citation.label ?? citation.target)}</button>`
            : /^https?:\/\//.test(citation.target)
            // Real OKF citations often carry a URL target with a short
            // label; those are external evidence, not graph nodes.
            ? `<a href="${escapeAttr(citation.target)}" target="_blank" rel="noreferrer">${escapeHtml(citation.label ?? citation.id)}</a>`
            : `<button type="button" class="os-kg-capsule-link" data-kg-link-target="${escapeAttr(citation.target)}">${escapeHtml(citation.label ?? citation.target)}</button>`}</li>
        `).join("")}
      </ul>
    `
    : "";
  const sources = detail.source_refs.length > 0
    ? `
      <h4>Sources</h4>
      <ul class="os-kg-capsule-sources">
        ${detail.source_refs.map((ref) => {
          const codeLink = codeDeepLinkForSourceRef(ref, detail);
          return `
          <li>${codeLink
            ? `<button type="button" class="os-kg-capsule-link" data-code-deeplink="${escapeAttr(codeLink)}">${escapeHtml(ref.kind)}: ${escapeHtml(ref.id)}</button>`
            : ref.url && /^https?:\/\//.test(ref.url)
            ? `<a href="${escapeAttr(ref.url)}" target="_blank" rel="noreferrer">${escapeHtml(ref.kind)}: ${escapeHtml(ref.id)}</a>`
            : `${escapeHtml(ref.kind)}: ${escapeHtml(ref.id)}`}</li>
        `;
        }).join("")}
      </ul>
    `
    : "";
  return `
    <div class="os-kg-capsule" data-testid="knowledge-graph-capsule">
      ${/^issues\/[A-Za-z][A-Za-z0-9_]*-[0-9]+$/i.test(detail.concept_id)
        ? `<button type="button" class="os-cross-graph-chip" data-task-issue-key="${escapeAttr(detail.concept_id.slice(7))}">Open task ${escapeHtml(detail.concept_id.slice(7))}</button>` : ""}
      ${chips ? `<div class="os-kg-capsule-chips">${chips}</div>` : ""}
      <div class="os-kg-capsule-body" data-testid="knowledge-graph-capsule-body">${renderMemoryMarkdown(detail.body_markdown)}</div>
      ${links}
      ${citations}
      ${sources}
    </div>
  `;
}

function codeDeepLinkForSourceRef(
  ref: NonNullable<MemoryConceptDetail["source_refs"]>[number],
  detail: MemoryConceptDetail,
): string | null {
  const repoId = ref.repo_id ?? codeRepoIdFromConceptScopes(detail);
  if (!repoId) return null;
  try {
    return ref.symbol_key
      ? codeDeepLinkForSymbol(repoId, ref.symbol_key)
      : ref.kind === "path"
        ? codeDeepLinkForFile(repoId, ref.id)
        : ref.kind === "code-symbol"
          ? codeDeepLinkForFile(repoId, legacyCodePathFromSourceRef(ref))
        : null;
  } catch {
    return null;
  }
}

function codeRepoIdFromConceptScopes(detail: MemoryConceptDetail): string | null {
  const scopeRefs = detail.frontmatter_view.opensymphony.scope_refs;
  if (!Array.isArray(scopeRefs)) return null;
  const repositoryIds = scopeRefs
    .filter((scope): scope is { kind: unknown; id: string } => (
      typeof scope === "object"
      && scope !== null
      && (scope as { kind?: unknown }).kind === "repository"
      && typeof (scope as { id?: unknown }).id === "string"
    ))
    .map((scope) => scope.id);
  return repositoryIds.length === 1 ? repositoryIds[0] : null;
}

function legacyCodePathFromSourceRef(
  ref: NonNullable<MemoryConceptDetail["source_refs"]>[number],
): string {
  return /^(.*):\d+:\d+-\d+:\d+$/.exec(ref.id)?.[1] ?? ref.id;
}

function isChipValue(value: unknown): boolean {
  return typeof value === "string" || typeof value === "number" || typeof value === "boolean"
    || (Array.isArray(value) && value.every((entry) => typeof entry === "string"));
}

function chipText(value: unknown): string {
  return Array.isArray(value) ? value.join(", ") : String(value);
}

/**
 * Clickable entity list for the visible snapshot (also the keyboard/screen-
 * reader path into the graph). Rendered in the narrow lower-left workspace
 * column; bind with bindKnowledgeGraphListNavigation.
 */
export function renderKnowledgeGraphNodeList(snapshot: MemoryGraphSnapshot | null, selectedNodeIds: readonly string[]): string {
  if (!snapshot || snapshot.nodes.length === 0) {
    return `<div class="os-empty">No graph data available.</div>`;
  }
  const selected = new Set(selectedNodeIds);
  return `
    <ul class="os-kg-list" data-testid="knowledge-graph-node-list" aria-label="Visible graph nodes">
      ${snapshot.nodes.map((node) => `
        <li class="${selected.has(node.id) ? "is-selected" : ""}">
          <button type="button" data-kg-node-id="${escapeAttr(node.id)}" ${selected.has(node.id) ? `aria-current="true"` : ""}>${escapeHtml(node.label)}</button>
          <span>${escapeHtml(node.kind)}</span>
        </li>
      `).join("")}
    </ul>
  `;
}

function prefersReducedMotion(): boolean {
  if (typeof globalThis.matchMedia !== "function") return false;
  try {
    return globalThis.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

function graphListNavigationDirection(key: string): -1 | 1 | "first" | "last" | null {
  switch (key) {
    case "ArrowUp":
    case "ArrowLeft":
      return -1;
    case "ArrowDown":
    case "ArrowRight":
      return 1;
    case "Home":
      return "first";
    case "End":
      return "last";
    default:
      return null;
  }
}

function canvasViewport(stage: HTMLElement | null): { width: number; height: number; ratio: number } {
  const rect = stage?.getBoundingClientRect();
  const width = Math.max(320, Math.floor(rect?.width || 640));
  const height = Math.max(260, Math.floor(rect?.height || 360));
  return { width, height, ratio: globalThis.devicePixelRatio || 1 };
}

function now(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}
