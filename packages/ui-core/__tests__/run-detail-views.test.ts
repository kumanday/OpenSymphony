/**
 * @jest-environment jsdom
 *
 * Fixture tests for diff, validation, approval, and run action views across
 * active, quiet, degraded, stalled, detached, cancel-failed, and terminal
 * run states.
 */

import { renderOpenSymphonyApp } from "../src/app-shell.js";
import { MockGatewayTransport } from "@opensymphony/api-client";
import { codeGraphFixtureDiffOverlays, codeGraphFixtureOutlines, createFixtureCodeGraphAdapter } from "@opensymphony/graph";
import { schemaVersionV1 } from "@opensymphony/gateway-schema";
import type {
  ApprovalRequest,
  ChangedFileEntry,
  DashboardSnapshot,
  FileDiffPage,
  GatewayCapabilities,
  RunDetail,
  RunValidationSummary,
  TaskGraphSnapshot,
} from "@opensymphony/gateway-schema";

const capabilities: GatewayCapabilities = {
  schema_version: schemaVersionV1(),
  gateway_version: "test-gw",
  supported_api_versions: ["1.0.0"],
  transports: [
    {
      transport: "loopback_http",
      modes: ["json"],
      supported_encodings: ["utf-8"],
      bidirectional: false,
    },
  ],
  features: [
    { feature: "task_graph", available: true, requires_auth: false },
    { feature: "terminal_stream", available: false, requires_auth: false },
  ],
  auth_modes: ["none"],
  max_event_page_size: 1000,
  max_terminal_frame_batch: 500,
};

const dashboard: DashboardSnapshot = {
  schema_version: schemaVersionV1(),
  generated_at: "2025-09-01T00:00:00Z",
  sequence: 1,
  health: "healthy",
  metrics: {
    running_issue_count: 1,
    retry_queue_depth: 0,
    total_input_tokens: 100,
    total_output_tokens: 50,
    total_cache_read_tokens: 25,
    total_cost_micros: 0,
  },
  projects: [
    {
      project_id: "proj-1",
      name: "Test Project",
      milestone_count: 1,
      issue_count: 1,
      running_count: 1,
      completed_count: 0,
      failed_count: 0,
    },
  ],
  recent_events: [],
};

const taskGraph: TaskGraphSnapshot = {
  schema_version: schemaVersionV1(),
  project_id: "proj-1",
  generated_at: "2025-09-01T00:00:00Z",
  root_ids: ["issue-1"],
  nodes: [
    {
      schema_version: schemaVersionV1(),
      node_id: "issue-1",
      kind: "issue",
      identifier: "run-414",
      title: "Run detail views",
      state: "In Progress",
      state_category: "in_progress",
      children: [],
      blocked_by: [],
      labels: [],
    },
  ],
};

const runDetail: RunDetail = {
  schema_version: schemaVersionV1(),
  run_id: "run-414",
  issue_id: "issue-414",
  issue_identifier: "COE-414",
  worker_id: "worker-1",
  status: "running",
  claimed_at: "2025-09-01T00:00:00Z",
  started_at: "2025-09-01T00:00:00Z",
  turn_count: 1,
  max_turns: 8,
  input_tokens: 100,
  output_tokens: 50,
  cache_read_tokens: 25,
  execution_profile: {
    effective_model: "gpt-test",
    requested_service_tier: "ultrafast",
    effective_service_tier: "ultrafast",
    service_tier_source: "workflow routing.service_tier",
    reasoning_effort: "high",
  },
  wait: { reason: "checks", detail: "CI is running", since: 1, tracker_state: "in progress" },
  issue_usage: {
    model_runs: 3,
    input_tokens: 900,
    cache_read_tokens: 700,
    output_tokens: 100,
    total_tokens: 1000,
  },
  runtime_seconds: 30,
  branch_name: "feat/coe-414-run-detail",
  pr_url: "https://github.com/kumanday/OpenSymphony/pull/414",
  allowed_actions: ["retry", "cancel", "rehydrate", "detach", "comment", "create_followup", "open_workspace", "debug"],
  safe_actions: {
    retry: true,
    cancel: true,
    rehydrate: true,
    detach: true,
  },
};

const files: ChangedFileEntry[] = [
  {
    path: "src/config.ts",
    change_kind: "modified",
    lines_added: 4,
    lines_removed: 1,
    size_bytes: 256,
  },
  {
    path: "src/new.ts",
    change_kind: "created",
    lines_added: 42,
    lines_removed: 0,
    size_bytes: 1024,
  },
];

const diff: FileDiffPage = {
  schema_version: schemaVersionV1(),
  run_id: "run-414",
  file_path: "src/config.ts",
  hunks: [
    {
      file_path: "src/config.ts",
      header: "@@ -1,3 +1,4 @@",
      start_line: 1,
      old_line_count: 3,
      new_line_count: 4,
      lines: [
        { type: "context", line: "const API_URL = 'https://example.com';" },
        { type: "deletion", line: "export const timeout = 5000;" },
        { type: "addition", line: "export const timeout = 10000;" },
        { type: "addition", line: "export const retries = 3;" },
      ],
    },
  ],
  total_lines_added: 2,
  total_lines_removed: 1,
};

const validation: RunValidationSummary = {
  schema_version: schemaVersionV1(),
  run_id: "run-414",
  generated_at: "2025-09-01T00:00:00Z",
  overall_status: "passed",
  commands: [
    {
      command_id: "cmd-1",
      command: "npm test",
      status: "passed",
      exit_code: 0,
      stdout_summary: "all tests passed",
    },
  ],
  evidence: [
    {
      evidence_id: "ev-1",
      label: "type coverage",
      status: "passed",
      summary: "Coverage is 92%",
      file_path: "src/config.ts",
      line_number: 7,
    },
  ],
};

const approvals: ApprovalRequest[] = [
  {
    schema_version: schemaVersionV1(),
    approval_id: "approval-1",
    run_id: "run-414",
    issue_id: "issue-414",
    kind: "file_write",
    title: "Allow config update",
    description: "Agent wants to update local config file.",
    actor: { actor_id: "agent-1", actor_kind: "agent", display_name: "OpenHands Agent" },
    target_context: {
      file_path: "src/config.ts",
      command: "write_file",
      issue_id: "issue-414",
      issue_identifier: "COE-414",
      run_id: "run-414",
    },
    risk_summary: { level: "medium", reasons: ["modifies tracked config"] },
    requested_at: "2025-09-01T00:00:00Z",
    status: "pending",
    correlation_id: "corr-approval-1",
  },
];

function buildTransport(run: RunDetail, snapshot = dashboard): MockGatewayTransport {
  return new MockGatewayTransport({
    baseUri: "http://127.0.0.1:2468",
    health: capabilities,
    snapshot,
    taskGraph,
    runDetails: [run],
    runFiles: [{ runId: run.run_id, files }],
    runDiffs: [{ runId: run.run_id, filePath: "src/config.ts", diff }],
    runApprovals: [{ runId: run.run_id, approvals }],
    runValidation: [{ runId: run.run_id, summary: validation }],
  });
}

function flushAsync(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function flushUntil(predicate: () => boolean, maxIterations = 40): Promise<void> {
  for (let i = 0; i < maxIterations; i++) {
    if (predicate()) return;
    await flushAsync();
  }
  throw new Error(`flushUntil timed out after ${maxIterations} iterations`);
}

async function openRun(root: HTMLElement): Promise<void> {
  await flushUntil(() => root.querySelector("[data-node-id='issue-1']") !== null);
  const node = root.querySelector("[data-node-id='issue-1']") as HTMLElement;
  node.click();
  await flushUntil(() => root.querySelector("[data-testid='run-action-bar']") !== null && root.querySelector(".os-run-head strong") !== null);
}

describe("Run detail views", () => {
  it("loads the run overlay and keeps Run Detail mounted after symbol navigation", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const transport = buildTransport(runDetail);
    const codePath = codeGraphFixtureOutlines[0].path;
    const codeDiff: FileDiffPage = {
      ...diff,
      file_path: codePath,
      hunks: [{ ...diff.hunks[0], file_path: codePath, header: "@@ -10,1 +10,1 @@", start_line: 10, lines: [{ type: "addition", line: "const changed = true;" }] }],
    };
    Object.assign(transport, {
      runFiles: async () => [{ ...files[0], path: codePath }],
      runDiffs: async () => codeDiff,
    });
    const codeAdapter = {
      ...createFixtureCodeGraphAdapter(),
      getFileOutline: async () => ({ ...codeGraphFixtureOutlines[0], run_id: runDetail.run_id }),
      getRunDiffOverlay: async () => codeGraphFixtureDiffOverlays[0],
    };
    const handle = renderOpenSymphonyApp({ root, mode: "web", transport, codeGraphAdapter: codeAdapter });
    await openRun(root);
    await flushUntil(() => root.querySelector("[data-testid='run-code-summary']") !== null);

    expect(root.querySelector("[data-testid='run-code-summary']")?.textContent).toContain("1 modified");
    expect(root.querySelector("[data-testid='run-code-delta-list']")).not.toBeNull();
    (root.querySelector("[data-testid='run-code-summary']") as HTMLButtonElement).click();
    await flushUntil(() => root.querySelector("[data-active-graph-surface='code']") !== null);
    expect(root.querySelector("[data-diff-symbol-action]")).not.toBeNull();
    (root.querySelector("[data-diff-symbol-action]") as HTMLButtonElement).click();
    await flushUntil(() => root.querySelector("[data-active-graph-surface='code']") !== null);
    expect(root.querySelector(".os-run-detail-panel")).not.toBeNull();
    expect(root.querySelector(".os-run-evidence-panel")).not.toBeNull();
    handle.destroy();
  });

  it("indexes a missing run base before opening the workspace symbol graph", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const transport = buildTransport(runDetail);
    const codePath = codeGraphFixtureOutlines[0].path;
    const fixtureAdapter = createFixtureCodeGraphAdapter();
    let indexed = false;
    let indexCalls = 0;
    Object.assign(transport, {
      runFiles: async () => [{ ...files[0], path: codePath }],
      runDiffs: async () => ({
        ...diff,
        file_path: codePath,
        hunks: [{ ...diff.hunks[0], file_path: codePath, header: "@@ -10,1 +10,1 @@", start_line: 10 }],
      }),
    });
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport,
      codeGraphAdapter: {
        ...fixtureAdapter,
        indexRepo: async (repoId) => {
          indexCalls += 1;
          const report = await fixtureAdapter.indexRepo(repoId);
          return {
            ...report,
            status: "accepted",
            parsed_files: 0,
            persisted_documents: 0,
            persisted_symbols: 0,
            persisted_edges: 0,
          };
        },
        getRunGraphSnapshot: async (_runId, repoId, options) => {
          if (!indexed) throw new Error("code_revision_not_found");
          return fixtureAdapter.getGraphSnapshot(repoId ?? "opensymphony", options);
        },
        getFileOutline: async () => ({ ...codeGraphFixtureOutlines[0], run_id: runDetail.run_id }),
        getRunDiffOverlay: async () => {
          throw new Error("diff overlay unavailable");
        },
      },
    });
    await openRun(root);
    await flushUntil(() => root.querySelector("[data-diff-symbol-action]") !== null);

    (root.querySelector("[data-diff-symbol-action]") as HTMLButtonElement).click();
    await flushUntil(() => root.querySelector("[data-active-graph-surface='code']") !== null);
    await flushUntil(() => indexCalls === 1);
    expect(root.querySelector("[data-testid='code-graph-status']")?.textContent).toContain("Indexing repository");
    expect(root.querySelector("[data-code-mode='neighborhood']")?.classList.contains("is-selected")).toBe(true);
    const app = handle as unknown as {
      pollCodeGraphIndex(): Promise<void>;
      state: { codeGraph: { selectedNodeIds: string[] } };
    };
    indexed = true;
    await app.pollCodeGraphIndex();
    await flushUntil(() => app.state.codeGraph.selectedNodeIds.includes("symbol:graphReducer"));
    expect(root.querySelector("[data-testid='code-graph-view-provenance']")?.textContent).toContain("Workspace-composed");
    await handle.destroy();
  });

  it("keeps a pending run overlay alive while selecting another file", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    let releaseOverlay!: (overlay: typeof codeGraphFixtureDiffOverlays[number]) => void;
    const pendingOverlay = new Promise<typeof codeGraphFixtureDiffOverlays[number]>((resolve) => {
      releaseOverlay = resolve;
    });
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
      codeGraphAdapter: {
        ...createFixtureCodeGraphAdapter(),
        getRunDiffOverlay: async () => pendingOverlay,
      },
    });

    await openRun(root);
    root.querySelector<HTMLElement>("[data-path='src/new.ts']")!.click();
    await flushAsync();
    expect(root.querySelector("[data-testid='run-code-summary']")).toBeNull();

    releaseOverlay(codeGraphFixtureDiffOverlays[0]);
    await flushUntil(() => root.querySelector("[data-testid='run-code-summary']") !== null);
    await handle.destroy();
  });

  it("shows provider failures while the daemon connection is live", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root, mode: "web",
      transport: buildTransport(runDetail, {
        ...dashboard, health: "degraded",
        provider_observations: [{
          provider: "github", repository: "github.com/acme/app", credential_source: "GH_TEAM",
          status: "rate_limited", authenticated: true, remaining: 0, limit: 5000, parked_tasks: 12,
          last_success_at: 1, reset_at: 2, next_attempt_at: 3, last_error: "rate_limited",
        }],
      }),
    });
    await flushUntil(() => !!root.querySelector(".os-provider-warning"));
    expect(root.querySelector(".os-provider-warning")?.textContent).toContain("GitHub rate limited · 12 parked");
    root.querySelector<HTMLElement>("[data-open-event-log]")!.click();
    await flushAsync();
    const report = root.querySelector("[data-testid='provider-observation']")?.textContent;
    expect(report).toContain("github.com/acme/app");
    expect(report).toContain("GH_TEAM · authenticated");
    expect(report).toContain("API remaining 0 / 5000");
    await handle.destroy();
  });

  it("renders changed files, diff, validation, approvals, and TUI-parity metadata", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
    });

    await openRun(root);

    expect(root.querySelector("[data-testid='changed-file-list']")).not.toBeNull();
    const fileItems = root.querySelectorAll("[data-testid='changed-file-item']");
    expect(fileItems.length).toBe(files.length);
    expect(root.querySelector("[data-testid='file-diff']")).not.toBeNull();
    expect(root.querySelector("[data-testid='validation-summary']")).not.toBeNull();
    expect(root.querySelector("[data-testid='approval-list']")).not.toBeNull();
    expect(root.querySelector("[data-testid='run-action-bar']")).not.toBeNull();
    const metricText = root.querySelector(".os-run-grid")?.textContent ?? "";
    expect(metricText).toContain("Turns1");
    expect(metricText).not.toContain("1 / 8");
    expect(metricText).not.toContain("Branchfeat/coe-414-run-detail");
    expect(metricText).toContain("Input100");
    expect(metricText).toContain("Cache25");
    expect(metricText).toContain("Output50");
    expect(metricText).toContain("Total150");
    const meta = (id: string) => root.querySelector(`[data-testid='${id}']`)?.textContent;
    expect(meta("run-wait")).toContain("Waiting for checksCI is running");
    expect(meta("run-model")).toContain("gpt-testeffort: high");
    expect(meta("run-service-tier")).toContain("ULTRAFAST - higher cost");
    expect(meta("run-service-tier")).toContain("workflow routing.service_tier");
    expect(meta("run-issue-usage")).toContain("3 runs, 1K tokens");
    expect(root.querySelector("[data-testid='run-branch']")?.textContent).toContain("feat/coe-414-run-detail");
    const pr = root.querySelector("a[href='https://github.com/kumanday/OpenSymphony/pull/414']") as HTMLAnchorElement;
    expect(pr).not.toBeNull();
    expect(pr.target).toBe("_blank");
    expect(pr.rel).toContain("noopener");
    expect(pr.rel).toContain("noreferrer");
    expect(pr.textContent).toBe("kumanday/OpenSymphony#414");
    expect(root.querySelector("[data-testid='run-pr']")?.textContent).toContain("Pull Request");
    expect(root.querySelector("[data-testid='run-pr']")?.textContent).toContain("kumanday/OpenSymphony#414");
    expect(root.querySelector(".os-lines-added")?.textContent).toBe("+4");
    expect(root.querySelector(".os-lines-removed")?.textContent).toBe("-1");

    await handle.destroy();
  });

  it("renders compact metric grid with explicit unknown fallbacks", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const run: RunDetail = {
      ...runDetail,
      turn_count: 2,
      max_turns: 0,
      runtime_seconds: 0,
      started_at: undefined,
    };
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(run),
    });

    await openRun(root);

    const metricText = root.querySelector(".os-run-grid")?.textContent ?? "";
    expect(metricText).toContain("Turns2");
    expect(metricText).not.toContain("2 /");
    expect(metricText).toContain("Runtimeunknown");
    expect(root.querySelector("style")?.textContent ?? "").toContain(
      ".os-run-detail-panel .os-run-grid { grid-template-columns: repeat(auto-fit, minmax(82px, 1fr));",
    );
    expect(root.querySelector("style")?.textContent ?? "").toContain(
      ".os-run-meta-row { display: grid; grid-template-columns: 48px minmax(0, 1fr);",
    );

    await handle.destroy();
  });

  it("shows pull request as missing when the run only has branch metadata", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const run: RunDetail = {
      ...runDetail,
      branch_name: "opensymphony/coe-461-memory-graph-dtos-and-gateway-endpoints",
      pr_url: undefined,
    };
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(run),
    });

    await openRun(root);

    expect(root.querySelector("[data-testid='run-branch']")?.textContent).toContain(
      "opensymphony/coe-461-memory-graph-dtos-and-gateway-endpoints",
    );
    expect(root.querySelector("[data-testid='run-pr']")?.textContent).toContain("Pull Request");
    expect(root.querySelector("[data-testid='run-pr']")?.textContent).toContain("Not found");
    expect(root.querySelector("[data-testid='run-pr'] a")).toBeNull();

    await handle.destroy();
  });

  it("hides validation and approval panels when no gateway data backs them", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const transport = new MockGatewayTransport({
      baseUri: "http://127.0.0.1:2468",
      health: capabilities,
      snapshot: dashboard,
      taskGraph,
      runDetails: [runDetail],
      runFiles: [{ runId: runDetail.run_id, files }],
      runDiffs: [{ runId: runDetail.run_id, filePath: "src/config.ts", diff }],
      runApprovals: [{ runId: runDetail.run_id, approvals: [] }],
      runValidation: [{
        runId: runDetail.run_id,
        summary: { ...validation, commands: [], evidence: [] },
      }],
    });
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport,
    });

    await openRun(root);

    expect(root.querySelector(".os-run-panels")).toBeNull();
    expect(root.querySelector("[data-testid='validation-summary']")).toBeNull();
    expect(root.querySelector("[data-testid='approval-list']")).toBeNull();

    await handle.destroy();
  });

  it("selecting a changed file updates the diff panel", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
    });

    await openRun(root);
    const fileItem = root.querySelector("[data-path='src/new.ts']") as HTMLElement;
    expect(fileItem).not.toBeNull();
    fileItem.click();
    await flushAsync();

    // The selected file gets the os-selected class after the DOM re-renders.
    const selectedItem = root.querySelector("[data-path='src/new.ts']") as HTMLElement;
    expect(selectedItem.classList.contains("os-selected")).toBe(true);

    await handle.destroy();
  });

  it("approval card shows actor, target context, and risk summary", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
    });

    await openRun(root);
    const approval = root.querySelector("[data-testid='approval-item']") as HTMLElement;
    expect(approval).not.toBeNull();
    expect(approval.textContent).toContain("OpenHands Agent");
    expect(approval.textContent).toContain("src/config.ts");
    expect(approval.textContent).toContain("COE-414");
    expect(approval.textContent).toContain("medium");
    expect(root.querySelector("[data-testid='approve-button']")).not.toBeNull();
    expect(root.querySelector("[data-testid='deny-button']")).not.toBeNull();

    await handle.destroy();
  });

  it("clicking a run action dispatches and renders the receipt and audit trail", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
    });

    await openRun(root);
    const actions = Array.from(root.querySelectorAll("[data-testid='run-action-button']")).map((button) =>
      (button as HTMLElement).dataset.action,
    );
    expect(actions).toEqual(["cancel", "open_workspace", "debug"]);
    const cancelButton = root.querySelector("[data-action='cancel']") as HTMLButtonElement;
    expect(cancelButton).not.toBeNull();
    expect(cancelButton.disabled).toBe(false);
    cancelButton.click();
    await flushAsync();

    expect(root.querySelector("[data-testid='action-receipt']")).not.toBeNull();
    expect(root.querySelector("[data-testid='audit-trail']")).not.toBeNull();
    const audit = root.querySelector("[data-testid='audit-trail-entry']") as HTMLElement;
    expect(audit).not.toBeNull();
    expect(audit.textContent).toContain("cancel");
    expect(audit.textContent).toContain("accepted");

    await handle.destroy();
  });

  it("submitting an approval decision updates the audit trail", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(runDetail),
    });

    await openRun(root);
    const explanation = root.querySelector("[data-testid='approval-explanation']") as HTMLInputElement;
    if (explanation) explanation.value = "approved in test";
    const approveButton = root.querySelector("[data-testid='approve-button']") as HTMLButtonElement;
    approveButton.click();
    await flushAsync();

    const audit = root.querySelector("[data-testid='audit-trail-entry']") as HTMLElement;
    expect(audit).not.toBeNull();
    expect(audit.textContent).toContain("approval_approved");
    expect(audit.textContent).toContain("approved in test");

    await handle.destroy();
  });
});

describe("Run action availability across states", () => {
  const cases: Array<{
    name: string;
    run: RunDetail;
    expectedDisabled: RunDetail["allowed_actions"];
    expectedWarnings: string[];
  }> = [
    {
      name: "active",
      run: { ...runDetail, liveness: { phase: "active", stream: "healthy" }, safe_actions: { retry: false, cancel: true, rehydrate: true, detach: false } },
      expectedDisabled: [],
      expectedWarnings: [],
    },
    {
      name: "quiet",
      run: { ...runDetail, liveness: { phase: "quiet", stream: "healthy" }, safe_actions: { retry: true, cancel: true, rehydrate: true, detach: false } },
      expectedDisabled: [],
      expectedWarnings: [],
    },
    {
      name: "degraded",
      run: { ...runDetail, liveness: { phase: "degraded", stream: "stale" }, safe_actions: { retry: false, cancel: true, rehydrate: true, detach: true } },
      expectedDisabled: [],
      expectedWarnings: [],
    },
    {
      name: "stalled",
      run: { ...runDetail, liveness: { phase: "stalled", stream: "dead" }, safe_actions: { retry: false, cancel: false, rehydrate: true, detach: true } },
      expectedDisabled: ["cancel"],
      expectedWarnings: ["cancel"],
    },
    {
      name: "detached",
      run: { ...runDetail, status: "released", release_reason: "cancelled", detached: true, liveness: { phase: "detached", stream: "dead" }, safe_actions: { retry: true, cancel: false, rehydrate: true, detach: false } },
      expectedDisabled: ["cancel"],
      expectedWarnings: ["cancel"],
    },
    {
      name: "cancel-failed",
      run: { ...runDetail, status: "released", release_reason: "cancel_failed", cancel_failed: true, liveness: { phase: "cancelled", stream: "dead" }, safe_actions: { retry: true, cancel: false, rehydrate: false, detach: true } },
      expectedDisabled: ["cancel"],
      expectedWarnings: ["cancel"],
    },
    {
      name: "terminal",
      run: { ...runDetail, status: "released", release_reason: "completed", liveness: { phase: "completed", stream: "healthy" }, safe_actions: { retry: false, cancel: false, rehydrate: true, detach: false } },
      expectedDisabled: ["cancel"],
      expectedWarnings: ["cancel"],
    },
  ];

  for (const { name, run, expectedDisabled, expectedWarnings } of cases) {
    it(`${name}: renders the expected action bar state`, async () => {
      const root = document.createElement("div");
      document.body.appendChild(root);
      const handle = renderOpenSymphonyApp({
        root,
        mode: "web",
        transport: buildTransport(run),
      });

      await openRun(root);
      const actions = Array.from(root.querySelectorAll("[data-testid='run-action-button']")).map((button) =>
        (button as HTMLElement).dataset.action,
      );
      expect(actions).toEqual(["cancel", "open_workspace", "debug"]);
      const phase = root.querySelector(".os-run-grid strong")?.textContent;
      expect(phase).toBe(run.liveness?.phase);

      for (const action of expectedDisabled) {
        const button = root.querySelector(`[data-action='${action}']`) as HTMLButtonElement | null;
        expect(button).not.toBeNull();
        expect(button?.disabled).toBe(true);
      }

      for (const action of expectedWarnings) {
        const warning = root.querySelector(`[data-action='${action}'] + .os-action-warning, [data-action='${action}'] ~ .os-action-warning`);
        expect(warning).not.toBeNull();
      }

      await handle.destroy();
    });
  }
});

describe("Detached and cancel-failed visibility", () => {
  it("shows detached and cancel-failed pills and diagnostics", async () => {
    const run: RunDetail = {
      ...runDetail,
      status: "released",
      release_reason: "cancel_failed",
      detached: true,
      cancel_failed: true,
      diagnostics: {
        cancel_failed: true,
        cancel_acknowledged: false,
      },
      liveness: { phase: "detached", stream: "dead" },
    };
    const root = document.createElement("div");
    document.body.appendChild(root);
    const handle = renderOpenSymphonyApp({
      root,
      mode: "web",
      transport: buildTransport(run),
    });

    await openRun(root);
    expect(root.querySelector("[data-testid='run-pill-detached']")).not.toBeNull();
    expect(root.querySelector("[data-testid='run-pill-cancel-state']")).not.toBeNull();
    expect(root.querySelector("[data-testid='cancel-failed']")).not.toBeNull();

    await handle.destroy();
  });
});
