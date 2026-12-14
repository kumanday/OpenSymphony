import type { RunDetail, RunEvent } from "@opensymphony/gateway-schema";
import { escapeAttr, escapeHtml } from "./html.js";
import { conversation, type Activity } from "./activity-items.js";

function renderProse(text: string): string {
  // Keep code literal, including incomplete code fences in a live message.
  return escapeHtml(text).split(/^```[^\n]*\n?/gm).map((part, index) => index % 2
    ? `<pre>${part}</pre>`
    : part.replace(/`([^`\n]+)`|\*\*([^*\n]+)\*\*/g, (_, code, bold) =>
      code ? `<code>${code}</code>` : `<strong>${bold}</strong>`)
  ).join("");
}

function stepLabel(row: Activity): string {
  if (row.status === "failed") return row.exitCode ? `Failed (exit ${row.exitCode})` : "Failed";
  if (row.status === "stopped") return "Stopped";
  const running = row.status === "running";
  if (row.verb === "read") return running ? "Reading" : "Read";
  switch (row.kind) {
    case "command": return row.label ? (running ? "Running" : "Ran")
      : running ? "Running command" : row.status === "done" ? "Ran command" : "Command output";
    case "file": return row.label ? (running ? "Editing" : "Edited") : "File change";
    case "tool": return row.label ? (running ? "Calling" : "Called") : "Tool call";
    default: return row.label;
  }
}

const stepIcon = {
  command: "M3 5l5 5-5 5m7 0h7",
  file: "M11 3H4v14h12V8zM11 3v5h5M7 11h6M7 14h4",
  tool: "M12 3a5 5 0 0 0-5 6l-4 5a2 2 0 0 0 3 3l5-5a5 5 0 0 0 6-6l-3 3-3-1-1-3z",
  event: "M3 5h14M3 10h14M3 15h9",
};

function renderRow(row: Activity, expanded: boolean): string {
  const attrs = `data-key="${escapeAttr(row.key)}" data-testid="run-activity-entry" data-event-id="${escapeAttr(row.id)}"`;
  if (row.kind === "message" || row.kind === "plan" || row.kind === "error") {
    const label = row.kind === "plan" ? "Plan" : row.kind === "error" ? "Error" : "";
    return `<div ${attrs} class="os-activity-prose os-activity-${row.kind}">${label ? `<strong>${label}</strong>` : ""}${renderProse(row.text.trim())}</div>`;
  }

  const title = row.kind === "command"
    ? row.label.replace(/^(?:\/[\w.-]+\/)*(?:ba|z)?sh -[lc]+ (['"])(.*)\1$/, "$2")
    : row.kind === "event" ? "" : row.label;
  const date = new Date(row.time);
  const time = Number.isNaN(date.getTime()) ? "" : date.toLocaleTimeString();
  const preview = row.label === "Prompt" ? "" : title || (row.kind === "command" ? time : expanded ? "" : row.text.replace(/\s+/g, " ").trim());
  const detail = row.text;
  const canExpand = Boolean(detail);
  const tag = canExpand ? "button" : "div";
  const control = canExpand ? `type="button" data-activity-toggle="${escapeAttr(row.key)}" aria-expanded="${expanded}"` : "";
  return `<div ${attrs} class="os-activity-step" data-status="${row.status ?? ""}">
    <${tag} class="os-activity-row" ${control} title="${escapeAttr(time)}">
      <svg width="16" height="16" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${stepIcon[row.verb === "read" ? "file" : row.kind]}"/></svg>
      <span class="os-activity-verb">${escapeHtml(stepLabel(row))}</span>
      <span class="os-activity-preview">${escapeHtml(preview)}</span>
      ${canExpand ? '<svg class="os-activity-chevron" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="M6 3l5 5-5 5"/></svg>' : ""}
    </${tag}>
    ${expanded && detail ? `<pre class="os-activity-detail">${escapeHtml(detail)}</pre>` : ""}
  </div>`;
}

function runStatus(run: RunDetail): string {
  if (run.release_reason === "retry_exhausted") return "Failed";
  if (run.release_reason === "cancelled") return "Cancelled";
  if (run.release_reason === "completed") return "Completed";
  if (run.liveness?.phase && run.liveness.phase !== "active") {
    const phase = run.liveness.phase.replaceAll("_", " ");
    return phase[0].toUpperCase() + phase.slice(1);
  }
  return { running: "Working", released: "Released", claimed: "Starting", retry_queued: "Retry queued", unclaimed: "Waiting" }[run.status];
}

export function renderRunActivity(run: RunDetail, events: RunEvent[] | null, expanded: Set<string>): string {
  const rows = conversation(events ?? []);
  const status = runStatus(run);
  if (run.status !== "running") {
    for (const row of rows) {
      if (row.status === "running") row.status = "stopped";
    }
  }
  const body = rows.map(row => renderRow(row, expanded.has(row.key))).join("");
  return `<div class="os-run-activity" data-run="${escapeAttr(run.run_id)}" data-testid="run-activity" role="log" aria-label="Conversation activity" tabindex="0">
      ${body || (events === null ? '<div class="os-empty">Loading conversation activity</div>' : status === "Working" ? "" : '<div class="os-empty">No recent activity</div>')}
      <div class="os-activity-lifecycle" data-testid="activity-lifecycle" data-working="${status === "Working"}">${escapeHtml(status)}</div>
    </div>
    <button type="button" data-activity-latest hidden>↓ Jump to latest</button>`;
}

function following(log: HTMLElement): boolean {
  return log.scrollHeight - log.scrollTop - log.clientHeight <= 12;
}

export function updateLatestButton(log: HTMLElement): void {
  const button = log.parentElement?.querySelector<HTMLButtonElement>("[data-activity-latest]");
  if (button) button.hidden = following(log);
}

// A rolling snapshot can discard rows above the reader. Preserve the first
// visible item and its offset, even when the list gets shorter.
export function captureActivityScroll(root: HTMLElement, keepPosition: boolean): () => void {
  const before = root.querySelector<HTMLElement>(".os-run-activity");
  const run = before?.dataset.run;
  const top = before?.scrollTop ?? 0;
  const follow = !before || (!keepPosition && following(before));
  const anchor = !follow && before ? Array.from(before.querySelectorAll<HTMLElement>("[data-key]"))
    .find(row => row.offsetTop + row.offsetHeight > top) : undefined;
  const offset = (anchor?.offsetTop ?? 0) - top;
  return () => {
    const log = root.querySelector<HTMLElement>(".os-run-activity");
    if (!log) return;
    if (follow || log.dataset.run !== run) {
      log.scrollTop = log.scrollHeight;
    } else {
      log.scrollTop = anchor && log.contains(anchor) ? anchor.offsetTop - offset : top;
    }
    updateLatestButton(log);
  };
}

export const activityStyles = `
  .os-evidence-toolbar { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin-bottom: 12px; }
  .os-evidence-toolbar .os-segmented { margin-bottom: 0; }
  .os-evidence-toolbar .os-history { flex: 1 1 100%; }
  .os-activity-inspector { display: flex; flex-direction: column; }
  .os-activity-pane {
    --activity-muted: #536170; --activity-accent: #23657b; --activity-bg: #f4f6f8;
    --activity-danger: #ae351d; --activity-rule: #d8dee4;
    flex: 1; min-height: 90px; position: relative; border-top: 1px solid var(--activity-rule);
  }
  .os-run-activity { position: absolute; inset: 0; overflow: auto; overflow-anchor: none; padding: 6px 6px 0 0; font-size: 14px; line-height: 1.55; }
  .os-activity-prose { padding: 9px 4px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .os-activity-plan > strong:first-child, .os-activity-error > strong:first-child { display: block; font-size: 12px; margin-bottom: 4px; color: var(--activity-accent); }
  .os-run-activity .os-activity-error, .os-run-activity .os-activity-error > strong:first-child, .os-activity-step[data-status="failed"] .os-activity-verb { color: var(--activity-danger); }
  .os-activity-prose code { font-size: 0.92em; padding: 1px 4px; background: var(--activity-bg); border-radius: 4px; }
  .os-activity-row { display: flex; align-items: center; gap: 7px; width: 100%; min-height: 30px; padding: 5px 4px; box-sizing: border-box; color: var(--activity-muted); background: transparent; border: none; font-size: 13px; text-align: left; }
  .os-activity-row svg { flex: none; }
  .os-activity-verb { flex: none; }
  .os-activity-step[data-status="running"] .os-activity-verb { color: var(--activity-accent); }
  .os-activity-preview { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font: 12px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace; }
  .os-activity-row:not(button) .os-activity-preview, .os-activity-row[aria-expanded="true"] .os-activity-preview { white-space: pre-wrap; overflow-wrap: anywhere; }
  .os-activity-row[aria-expanded="true"] .os-activity-chevron { transform: rotate(90deg); }
  .os-activity-detail, .os-activity-prose pre { margin: 4px 0 8px; color: inherit; white-space: pre-wrap; overflow-wrap: anywhere; padding: 10px 12px; border-radius: 6px; background: var(--activity-bg); font: 12px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace; }
  .os-activity-detail { margin-left: 24px; }
  .os-activity-lifecycle { display: flex; align-items: center; gap: 8px; margin: 10px 5px 4px; color: var(--activity-muted); font-size: 13px; }
  .os-activity-lifecycle::before { content: ""; width: 7px; height: 7px; border-radius: 50%; background: currentColor; }
  .os-activity-lifecycle[data-working="true"] { color: var(--activity-accent); }
  @media (prefers-reduced-motion: no-preference) {
    .os-activity-lifecycle[data-working="true"]::before { animation: os-working 1.4s ease-in-out infinite alternate; }
    @keyframes os-working { to { opacity: 0.38; } }
  }
  .os-activity-pane [data-activity-latest] { position: absolute; inset: auto 18px 6px auto; font-size: 12px; border-radius: 18px; padding: 5px 12px; color: var(--activity-accent); box-shadow: 0 2px 8px #0002; }
  @media (max-width: 980px) {
    .os-activity-pane { flex: 0 0 clamp(220px, 50vh, 520px); }
  }
  @media (prefers-color-scheme: dark) {
    .os-activity-pane { --activity-muted: #a9b6c4; --activity-accent: #8bd0e6; --activity-bg: #0f151b; --activity-danger: #ffa79e; --activity-rule: #2a3440; }
  }
`;
