/**
 * @jest-environment jsdom
 *
 * Live-refresh behavior regression tests.
 *
 * The 5s poll used to re-apply a selection captured before its awaits (so a
 * task the user clicked mid-refresh was reverted), null evidence state while
 * loading (panels flashed empty), and rebuild the whole DOM via innerHTML
 * (focus and input state were lost). These tests pin the fixed behavior:
 * refreshes resolve selection at apply time, abandon their results when the
 * user navigates mid-flight, and re-render without stealing focus.
 */

import { renderOpenSymphonyApp } from "../src/app-shell.js";
import { MockGatewayTransport } from "@opensymphony/api-client";
import { schemaVersionV1 } from "@opensymphony/gateway-schema";
import type {
  ChangedFileEntry,
  DashboardSnapshot,
  FileDiffPage,
  GatewayCapabilities,
  RunDetail,
  RunEventPage,
  TaskGraphSnapshot,
} from "@opensymphony/gateway-schema";

const capabilities: GatewayCapabilities = {
  schema_version: schemaVersionV1(),
  gateway_version: "live-refresh-test",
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
  ],
  auth_modes: ["none"],
  max_event_page_size: 1000,
  max_terminal_frame_batch: 500,
};

const dashboard: DashboardSnapshot = {
  schema_version: schemaVersionV1(),
  generated_at: "2025-09-01T00:00:00Z",
  sequence: 7,
  health: "healthy",
  metrics: {
    running_issue_count: 1,
    retry_queue_depth: 0,
    total_input_tokens: 100,
    total_output_tokens: 50,
    total_cache_read_tokens: 10,
    total_cost_micros: 1,
  },
  projects: [
    {
      project_id: "proj-alpha",
      name: "Alpha",
      milestone_count: 1,
      issue_count: 2,
      running_count: 1,
      completed_count: 0,
      failed_count: 0,
    },
  ],
  recent_events: [],
};

const taskGraph: TaskGraphSnapshot = {
  schema_version: schemaVersionV1(),
  project_id: "proj-alpha",
  generated_at: "2025-09-01T00:00:00Z",
  root_ids: ["node-a"],
  nodes: [
    {
      schema_version: schemaVersionV1(),
      node_id: "node-a",
      kind: "issue",
      identifier: "RUN-A",
      title: "First task",
      state: "In Progress",
      state_category: "in_progress",
      children: [],
      blocked_by: [],
      labels: [],
    },
    {
      schema_version: schemaVersionV1(),
      node_id: "node-b",
      kind: "issue",
      identifier: "RUN-B",
      title: "Second task",
      state: "Todo",
      state_category: "todo",
      children: [],
      blocked_by: [],
      labels: [],
    },
  ],
};

function buildRunDetail(runId: string): RunDetail {
  return {
    schema_version: schemaVersionV1(),
    run_id: runId,
    issue_id: `issue-${runId}`,
    issue_identifier: runId,
    worker_id: "worker-alpha",
    status: "running",
    claimed_at: "2025-09-01T00:00:00Z",
    started_at: "2025-09-01T00:00:30Z",
    turn_count: 1,
    max_turns: 8,
    input_tokens: 10,
    output_tokens: 5,
    cache_read_tokens: 1,
    runtime_seconds: 30,
    workspace_path: `/tmp/opensymphony/projects/${runId}`,
    safe_actions: {
      retry: false,
      cancel: true,
      rehydrate: true,
      detach: false,
    },
  };
}

const changedFiles: ChangedFileEntry[] = [
  { path: "src/config.ts", change_kind: "modified", lines_added: 12, lines_removed: 3 },
  { path: "src/other.ts", change_kind: "modified", lines_added: 4, lines_removed: 1 },
];

function buildFileDiff(runId: string, filePath: string): FileDiffPage {
  return {
    schema_version: schemaVersionV1(),
    run_id: runId,
    file_path: filePath,
    hunks: [
      {
        file_path: filePath,
        header: "@@ -1 +1 @@",
        start_line: 1,
        old_line_count: 1,
        new_line_count: 1,
        lines: [{ type: "addition", line: `// ${filePath}` }],
      },
    ],
    total_lines_added: 1,
    total_lines_removed: 0,
  };
}

function buildRunEvents(runId: string): RunEventPage {
  return {
    schema_version: schemaVersionV1(),
    run_id: runId,
    events: [
      {
        sequence: 1,
        event_id: `${runId}-evt-1`,
        happened_at: "2025-09-01T00:00:05Z",
        kind: "ActionEvent",
        summary: `action for ${runId}`,
      },
    ],
  };
}

/**
 * Transport whose task-graph reads can be gated so a live refresh can be
 * frozen mid-flight while the test simulates user navigation.
 */
class GatedTransport extends MockGatewayTransport {
  taskGraphReads = 0;
  runDetailGateHits = 0;
  private gateFromRead = Number.POSITIVE_INFINITY;
  private gatedRunDetailId: string | null = null;
  private gateResolvers: Array<() => void> = [];

  /** Gate task-graph reads starting with the given 1-based read number. */
  gateTaskGraphFromRead(read: number): void {
    this.gateFromRead = read;
  }

  /** Gate run-detail reads for one specific run id. */
  gateRunDetailFor(runId: string | null): void {
    this.gatedRunDetailId = runId;
  }

  releaseGatedReads(): void {
    const resolvers = this.gateResolvers.splice(0);
    resolvers.forEach((resolve) => resolve());
  }

  override async taskGraph(projectId: string): Promise<TaskGraphSnapshot> {
    this.taskGraphReads += 1;
    if (this.taskGraphReads >= this.gateFromRead) {
      await new Promise<void>((resolve) => {
        this.gateResolvers.push(resolve);
      });
    }
    return super.taskGraph(projectId);
  }

  override async runDetail(runId: string): Promise<RunDetail> {
    if (runId === this.gatedRunDetailId) {
      this.runDetailGateHits += 1;
      await new Promise<void>((resolve) => {
        this.gateResolvers.push(resolve);
      });
    }
    return super.runDetail(runId);
  }
}

function buildGatedTransport(): GatedTransport {
  return new GatedTransport({
    baseUri: "http://127.0.0.1:2468",
    health: capabilities,
    snapshot: dashboard,
    taskGraph,
    runDetails: [buildRunDetail("RUN-A"), buildRunDetail("RUN-B")],
    runFiles: [
      { runId: "RUN-A", files: changedFiles },
      { runId: "RUN-B", files: changedFiles },
    ],
    runDiffs: [
      { runId: "RUN-A", filePath: "src/config.ts", diff: buildFileDiff("RUN-A", "src/config.ts") },
      { runId: "RUN-A", filePath: "src/other.ts", diff: buildFileDiff("RUN-A", "src/other.ts") },
      { runId: "RUN-B", filePath: "src/config.ts", diff: buildFileDiff("RUN-B", "src/config.ts") },
      { runId: "RUN-B", filePath: "src/other.ts", diff: buildFileDiff("RUN-B", "src/other.ts") },
    ],
    runEvents: [buildRunEvents("RUN-A"), buildRunEvents("RUN-B")],
  });
}

interface LiveRefreshDriver {
  requestLiveRefresh(): Promise<void>;
}

function flushAsync(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function flushUntil(
  predicate: () => boolean,
  maxIterations = 40,
): Promise<void> {
  for (let i = 0; i < maxIterations; i++) {
    if (predicate()) return;
    await flushAsync();
  }
  throw new Error(
    `flushUntil timed out after ${maxIterations} iterations waiting for predicate`,
  );
}

async function mountApp(transport: MockGatewayTransport): Promise<{
  root: HTMLElement;
  handle: Awaited<ReturnType<typeof renderOpenSymphonyApp>>;
}> {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const handle = renderOpenSymphonyApp({
    root,
    mode: "desktop",
    title: "Live Refresh Test",
    transport,
  });
  await flushUntil(() => root.querySelector(".os-run-head strong")?.textContent === "RUN-A");
  await flushUntil(() => root.querySelector("[data-testid='changed-file-item']") !== null);
  return { root, handle };
}

function selectedNode(root: HTMLElement): string | null {
  return root.querySelector<HTMLElement>("[data-node-id].os-node-selected, [data-node-id][aria-selected='true'], [data-node-id][data-selected='true'], [data-node-id].is-selected")?.dataset.nodeId
    ?? root.querySelector(".os-run-head strong")?.textContent
    ?? null;
}

afterEach(() => {
  document.body.replaceChildren();
});

describe("live refresh vs. user navigation", () => {
  it("keeps a parked issue and its activity across refreshes without an active run id", async () => {
    const transport = buildGatedTransport();
    jest.spyOn(transport, "taskGraph").mockResolvedValue({
      ...taskGraph,
      nodes: taskGraph.nodes.map(node => node.identifier === "RUN-B" ? {
        ...node, state: "In Progress", state_category: "in_progress",
        runtime_overlay: { eligible: false, queued: true, retry_count: 1 },
      } : node),
    });
    const { root, handle } = await mountApp(transport);
    const driver = handle as unknown as LiveRefreshDriver;
    root.querySelector<HTMLElement>("[data-node-id='node-b']")!.click();
    await flushUntil(() => root.querySelector(".os-run-head strong")?.textContent === "RUN-B");
    root.querySelector<HTMLElement>("[data-evidence-view='activity']")!.click();
    const read = jest.spyOn(transport, "runDetail").mockResolvedValue({
      ...buildRunDetail("RUN-B"), status: "retry_queued",
      wait: { reason: "review", detail: "Waiting for CI", since: 1, tracker_state: "in progress" },
    });
    await driver.requestLiveRefresh();
    expect(root.querySelector("[data-testid='run-wait']")?.textContent).toContain("Waiting for CI");
    read.mockRejectedValueOnce(new Error("temporary failure"));
    await driver.requestLiveRefresh();
    expect(root.querySelector(".os-run-head strong")?.textContent).toBe("RUN-B");
    expect(root.textContent).toContain("Run data is stale");
    expect(root.querySelector("[data-testid='run-action-bar']")).toBeNull();
    await driver.requestLiveRefresh();
    expect(root.textContent).not.toContain("Run data is stale");
    expect(root.querySelector("[data-testid='run-action-bar']")).not.toBeNull();
    expect(root.querySelector("[data-evidence-view='activity']")?.classList.contains("is-selected")).toBe(true);
    await handle.destroy();
  });

  it("does not cancel an issue lookup when a refresh starts after the click", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    transport.gateRunDetailFor("RUN-B");
    root.querySelector<HTMLElement>("[data-node-id='node-b']")!.click();
    await flushUntil(() => transport.runDetailGateHits === 1);
    await (handle as unknown as LiveRefreshDriver).requestLiveRefresh();
    transport.releaseGatedReads();
    await flushAsync();
    expect(root.querySelector(".os-run-head strong")?.textContent).toBe("RUN-B");
    await handle.destroy();
  });

  it("does not revert a task the user opened while a refresh was in flight", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    const driver = handle as unknown as LiveRefreshDriver;

    // Freeze the next task-graph read: the refresh will hang there while the
    // user clicks a different task.
    transport.gateTaskGraphFromRead(transport.taskGraphReads + 1);
    const refresh = driver.requestLiveRefresh();
    await flushUntil(() => transport.taskGraphReads >= 2);

    const nodeB = root.querySelector<HTMLElement>("[data-node-id='node-b']");
    expect(nodeB).not.toBeNull();
    nodeB!.click();
    await flushUntil(() => root.querySelector(".os-run-head strong")?.textContent === "RUN-B");

    transport.releaseGatedReads();
    await refresh;
    await flushAsync();

    // The stale refresh must not restore RUN-A.
    expect(root.querySelector(".os-run-head strong")?.textContent).toBe("RUN-B");
    expect(selectedNode(root)).toContain("node-b");

    await handle.destroy();
  });

  it("preserves the selected diff file and evidence view across a refresh", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    const driver = handle as unknown as LiveRefreshDriver;

    // Select the non-default diff file.
    const otherFile = root.querySelector<HTMLElement>("[data-testid='changed-file-item'][data-path='src/other.ts']");
    expect(otherFile).not.toBeNull();
    otherFile!.click();
    await flushUntil(() =>
      root.querySelector("[data-testid='file-diff']")?.getAttribute("data-file-path") === "src/other.ts",
    );

    await driver.requestLiveRefresh();
    await flushAsync();

    const selectedFile = root.querySelector<HTMLElement>("[data-testid='changed-file-item'].os-selected");
    expect(selectedFile?.dataset.path).toBe("src/other.ts");
    expect(root.querySelector("[data-testid='file-diff']")?.getAttribute("data-file-path")).toBe("src/other.ts");

    // Same for the Activity evidence view.
    root.querySelector<HTMLElement>("[data-evidence-view='activity']")!.click();
    await flushUntil(() =>
      root.querySelector("[data-evidence-view='activity']")?.classList.contains("is-selected") ?? false,
    );
    await driver.requestLiveRefresh();
    await flushAsync();
    expect(root.querySelector("[data-evidence-view='activity']")?.classList.contains("is-selected")).toBe(true);

    await handle.destroy();
  });

  it("keeps evidence panels populated during a refresh instead of flashing empty", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    const driver = handle as unknown as LiveRefreshDriver;

    // Freeze the refresh mid-flight and force a re-render: previously the
    // refresh nulled runFiles/runDiff up front, so any render in that window
    // showed empty panels.
    transport.gateTaskGraphFromRead(transport.taskGraphReads + 1);
    const refresh = driver.requestLiveRefresh();
    await flushUntil(() => transport.taskGraphReads >= 2);

    expect(root.querySelectorAll("[data-testid='changed-file-item']").length).toBeGreaterThan(0);
    expect(root.querySelector("[data-testid='file-diff']")).not.toBeNull();

    transport.releaseGatedReads();
    await refresh;
    expect(root.querySelectorAll("[data-testid='changed-file-item']").length).toBeGreaterThan(0);
    expect(root.querySelector("[data-testid='file-diff']")).not.toBeNull();

    await handle.destroy();
  });

  it("does not cancel an in-flight task open when a stale diff file is clicked", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);

    const staleFile = root.querySelector<HTMLElement>("[data-testid='changed-file-item'][data-path='src/other.ts']");
    expect(staleFile).not.toBeNull();
    // Freeze RUN-B's detail read so opening node-b hangs mid-flight.
    transport.gateRunDetailFor("RUN-B");
    root.querySelector<HTMLElement>("[data-node-id='node-b']")!.click();
    await flushUntil(() => transport.runDetailGateHits >= 1);

    // The previous run is removed synchronously. Even a queued click
    // against its detached button cannot cancel the new detail request.
    expect(root.contains(staleFile)).toBe(false);
    staleFile!.click();
    await flushAsync();

    transport.gateRunDetailFor(null);
    transport.releaseGatedReads();
    await flushUntil(() => root.querySelector(".os-run-head strong")?.textContent === "RUN-B");

    // The opened run applied; its diff selection reset to the new run's data.
    expect(root.querySelector(".os-run-head strong")?.textContent).toBe("RUN-B");

    await handle.destroy();
  });

  it("keeps focus and typed text in the task filter across a refresh", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    const driver = handle as unknown as LiveRefreshDriver;

    const search = root.querySelector<HTMLInputElement>("[data-tg-filter='search']");
    expect(search).not.toBeNull();
    search!.focus();
    search!.value = "half-typed query";

    await driver.requestLiveRefresh();
    await flushAsync();

    const searchAfter = root.querySelector<HTMLInputElement>("[data-tg-filter='search']");
    expect(document.activeElement).toBe(searchAfter);
    expect(searchAfter?.value).toBe("half-typed query");

    await handle.destroy();
  });
});

describe("conversation activity", () => {
  // Real run pages have newest-first sequence numbers and can include
  // several notifications for one item with the same wall clock time.
  function page(...entries: [string, string, string, Record<string, unknown>?][]): RunEventPage {
    return {
      schema_version: schemaVersionV1(),
      run_id: "RUN-A",
      events: entries.reverse().map(([id, method, summary, params], index) => ({
        sequence: index + 1,
        event_id: id,
        happened_at: "2025-09-01T00:00:05Z",
        kind: "codex." + method,
        summary,
        payload: { method, params: { turnId: "turn", ...params } },
      })),
    };
  }

  it("updates a single message and command in place while preserving an expanded step", async () => {
    const transport = buildGatedTransport();
    const item = { id: "cmd", type: "commandExecution", command: "RAW_PRIVATE" };
    const start: Parameters<typeof page> = [
      ["msg", "item/agentMessage/delta", "Codex assistant: I’ll run `cargo test`."],
      ["turn", "item/started", "Codex command: /bin/zsh -lc 'cargo test'", { item }],
      ["cmd", "item/commandExecution/outputDelta", "Codex command output: first", { delta: "RAW_PRIVATE" }],
      ["thought", "item/reasoning/summaryTextDelta", "Codex event: item/reasoning/summaryTextDelta"],
    ];
    const events = jest.spyOn(transport, "runEvents").mockResolvedValue(page(...start));
    const { root, handle } = await mountApp(transport);
    try {
      const driver = handle as unknown as { refreshActivity(): Promise<void> };
      root.querySelector<HTMLButtonElement>("[data-evidence-view='activity']")!.click();
      const log = root.querySelector<HTMLElement>("[role=log]")!;
      const rows = () => Array.from(log.querySelectorAll("[data-event-id]"), el => el.getAttribute("data-event-id"));
      expect(rows()).toEqual(["msg", "cmd"]);
      expect(log.querySelector("code")?.textContent).toBe("cargo test");
      expect(log.textContent).not.toMatch(/first|codex\.|RAW_PRIVATE/i);
      const command = log.querySelector<HTMLButtonElement>("[data-activity-toggle]")!;
      expect(command.textContent).toContain("Running");
      command.click();
      command.focus();
      expect(log.querySelector("pre")?.textContent).toBe("first");
      const reads = transport.taskGraphReads;
      events.mockResolvedValue(page(
        ...start,
        ["cmd", "item/commandExecution/outputDelta", "Codex command output: first\nsecond"],
        ["turn", "item/completed", "Codex command: cargo test", { item: { ...item, exitCode: 1 } }],
        ["next", "item/agentMessage/delta", "Codex assistant: Checking"],
      ));
      await driver.refreshActivity();
      expect(transport.taskGraphReads).toBe(reads);
      expect(rows()).toEqual(["msg", "cmd", "next"]);
      expect(document.activeElement).toBe(command);
      expect(command.textContent).toContain("Failed (exit 1)");
      expect(command.getAttribute("aria-expanded")).toBe("true");
      expect(log.querySelector("pre")?.textContent).toBe("first\nsecond");
      const message = log.querySelector("[data-event-id=next]")!;

      events.mockResolvedValue(page(
        ["next", "item/agentMessage/delta", "Codex assistant: Checking"],
        ["turn", "item/completed", "Codex assistant: **Checked** <img src=x>", { item: { id: "next", type: "agentMessage", text: "RAW_PRIVATE" } }],
      ));
      await driver.refreshActivity();
      expect(rows()).toEqual(["next"]);
      expect(log.querySelector("[data-event-id=next]")).toBe(message);
      expect(message.querySelector("strong")?.textContent).toBe("Checked");
      expect(message.textContent).toBe("Checked <img src=x>");
      expect(log.querySelector("img")).toBeNull();
    } finally {
      await handle.destroy();
    }
  });

  it("polls only an open Activity pane and reads older output previews without exposing raw payloads", async () => {
    const transport = buildGatedTransport();
    const { root, handle } = await mountApp(transport);
    const item = { id: "old", type: "commandExecution", command: "RAW_PRIVATE" };
    const events = jest.spyOn(transport, "runEvents").mockResolvedValue(page(
      ["turn", "item/started", "Codex event: item/started", { item }],
      ["old", "item/commandExecution/outputDelta", "Codex command output: first"],
      ["old", "item/commandExecution/outputDelta", "Codex command output: token=[redacted]"],
      ["turn", "item/completed", "Codex event: item/completed", { item }],
    ));
    jest.useFakeTimers();
    try {
      await jest.advanceTimersByTimeAsync(750);
      expect(events).not.toHaveBeenCalled();
      root.querySelector<HTMLButtonElement>("[data-evidence-view='activity']")!.click();
      await jest.advanceTimersByTimeAsync(750);
      expect(events).toHaveBeenCalledTimes(1);
      const log = root.querySelector<HTMLElement>(".os-run-activity")!;
      expect(log.querySelectorAll("[data-activity-toggle]")).toHaveLength(1);
      expect(log.textContent).not.toMatch(/RAW_PRIVATE|first|codex|token=/i);
      log.querySelector<HTMLButtonElement>("button")!.click();
      expect(log.querySelector("pre")?.textContent).toBe("first\ntoken=[redacted]");
      events.mockRejectedValueOnce(new Error("offline"));
      await jest.advanceTimersByTimeAsync(750);
      expect(log.querySelector("pre")?.textContent).toBe("first\ntoken=[redacted]");
      events.mockResolvedValue(page(
        ["turn", "item/completed", "Codex command: echo hello\nhello", { item }],
      ));
      await jest.advanceTimersByTimeAsync(750);
      expect(log.querySelector(".os-activity-preview")?.textContent).toBe("echo hello");
      expect(log.querySelector("pre")?.textContent).toBe("hello");
      root.querySelector<HTMLButtonElement>("[data-evidence-view='diff']")!.click();
      await jest.advanceTimersByTimeAsync(750);
      expect(events).toHaveBeenCalledTimes(3);
    } finally {
      jest.useRealTimers();
      await handle.destroy();
    }
  });

  it("follows new output, keeps a reader's position, and ignores a late reply after leaving Activity", async () => {
    const transport = buildGatedTransport();
    const events = jest.spyOn(transport, "runEvents");
    const { root, handle } = await mountApp(transport);
    try {
      const driver = handle as unknown as { refreshActivity(): Promise<void> };
      root.querySelector<HTMLButtonElement>("[data-evidence-view='activity']")!.click();
      const log = root.querySelector<HTMLElement>(".os-run-activity")!;
      const jump = root.querySelector<HTMLButtonElement>("[data-activity-latest]")!;
      let height = 400;
      let top = 200;
      Object.defineProperties(log, {
        scrollHeight: { get: () => height + (log.textContent?.includes("New text") ? 100 : 0) },
        clientHeight: { value: 200 },
        scrollTop: { get: () => top, set: value => { top = Math.min(value, log.scrollHeight - 200); } },
      });
      events.mockResolvedValue(page(["msg", "item/agentMessage/delta", "Codex assistant: New text"]));
      await driver.refreshActivity();
      expect(top).toBe(300);
      expect(jump.hidden).toBe(true);
      log.scrollTop = 40;
      log.dispatchEvent(new Event("scroll"));
      expect(jump.hidden).toBe(false);
      height = 550;
      events.mockResolvedValue(page(["msg", "item/agentMessage/delta", "Codex assistant: New text arrived"]));
      await driver.refreshActivity();
      expect(top).toBe(40);
      jump.click();
      expect(top).toBe(450);
      expect(jump.hidden).toBe(true);

      let resolve!: (value: RunEventPage) => void;
      events.mockReturnValueOnce(new Promise<RunEventPage>(done => { resolve = done; }));
      const pending = driver.refreshActivity();
      root.querySelector<HTMLButtonElement>("[data-evidence-view='diff']")!.click();
      resolve(page(["late", "item/agentMessage/delta", "Codex assistant: Late response"]));
      await pending;
      expect(root.querySelector("[data-testid='file-diff']")).not.toBeNull();
      expect(root.textContent).not.toContain("Late response");
      expect(root.querySelector(".os-run-activity")).toBeNull();
    } finally {
      await handle.destroy();
    }
  });
});
