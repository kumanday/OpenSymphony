import type { RunEvent } from "@opensymphony/gateway-schema";

type ActivityKind = "message" | "plan" | "command" | "file" | "tool" | "error" | "event";

export interface Activity {
  anonymousStream?: string;
  verb?: "read";
  key: string;
  id: string;
  kind: ActivityKind;
  label: string;
  text: string;
  time: string;
  status?: "running" | "done" | "failed" | "stopped";
  exitCode?: number;
}

// Run pages are newest first. Their sequence is the one-based page position,
// so a higher number is older when several notifications share a millisecond.
function oldestFirst(a: RunEvent, b: RunEvent): number {
  return (Date.parse(a.happened_at) || 0) - (Date.parse(b.happened_at) || 0)
    || b.sequence - a.sequence;
}

export function isTelemetryEventKind(kind: string): boolean {
  return kind === "codex.thread/tokenUsage/updated" || kind === "codex.turn/diff/updated";
}

const itemKinds: Record<string, ActivityKind> = {
  agentMessage: "message",
  commandExecution: "command",
  plan: "plan",
  fileChange: "file",
  mcpToolCall: "tool",
  dynamicToolCall: "tool",
  webSearch: "tool",
};

function displayKind(type: string): ActivityKind | undefined {
  return Object.hasOwn(itemKinds, type) ? itemKinds[type] : undefined;
}

// Display only the adapter's redacted Codex summaries. Payloads supply
// correlation and status, never raw commands, message text or tool output.
export function conversation(events: RunEvent[]): Activity[] {
  const rows: Activity[] = [];
  const items = new Map<string, Activity>();
  for (const event of [...events].sort(oldestFirst)) {
    const { kind, event_id: id, summary, happened_at: time } = event;
    if (isTelemetryEventKind(kind) || kind === "routing.decision") continue;
    const payload = objectRecord(event.payload) ?? objectRecord(objectRecord(event.raw_payload)?.payload)
      ?? objectRecord(event.raw_payload) ?? {};
    if (kind.startsWith("acp.")) {
      acpActivity(event, payload, rows, items);
      continue;
    }
    if (openHandsActivity(event, payload, rows, items)) continue;
    const method = kind.replace(/^codex\./, "");
    if (/^(item\/reasoning\/|thread\/|turn\/(started|completed|cancell?ed)$)/.test(method)) continue;

    const lifecycle = method === "item/started" || method === "item/completed";
    const delta = /^item\/(agentMessage|plan|commandExecution)\/(delta|outputDelta)$/.exec(method);
    if (lifecycle || delta) {
      const params = objectRecord(payload?.params) ?? payload;
      const item = objectRecord(params?.item);
      const itemId = stringField(item, "id") ?? stringField(params, "itemId") ?? id;
      const turn = stringField(params, "turnId") ?? "";
      const type = delta?.[1] ?? stringField(item, "type") ?? stringField(params, "type") ?? "";
      const activityKind = displayKind(type);
      if (!activityKind || !itemId) continue;
      const key = JSON.stringify([turn, activityKind, itemId]);
      let row = items.get(key);
      if (!row) {
        row = { key, id: itemId, kind: activityKind, label: "", text: "", time };
        items.set(key, row);
        rows.push(row);
      }
      row.time = time;
      const completed = method === "item/completed";
      if (completed) {
        const status = stringField(item, "status");
        if (typeof item?.exitCode === "number") row.exitCode = item.exitCode;
        row.status = status === "failed" || status === "declined" || (row.exitCode ?? 0) !== 0
          ? "failed" : status === "interrupted" ? "stopped" : "done";
      } else if (!row.status && method === "item/started") {
        row.status = "running";
      }
      if (summary.startsWith("Codex item ")) continue;
      const value = summary.replace(/^Codex (assistant|plan|command output|command|file|tool): ?/, "")
        .replaceAll("Codex event: " + method, "");
      if (!value.trim()) continue;
      if (lifecycle && activityKind !== "message" && activityKind !== "plan") {
        const split = activityKind === "command" ? value.indexOf("\n") : -1;
        row.label = split < 0 ? value : value.slice(0, split);
        if (split >= 0) row.text = value.slice(split + 1);
      } else {
        // Older gateways deliver separate command previews. New snapshots
        // and the completed assistant item contain the entire preview.
        row.text = completed || value.startsWith(row.text) ? value
          : row.text + (activityKind === "command" ? "\n" : " ") + value;
      }
      continue;
    }

    const codex = kind.startsWith("codex.");
    if (codex && summary === "Codex event: " + method) continue;
    const text = codex ? summary.replace(/^Codex (app-server error: )?/, "") : eventDisplaySummary(event);
    const message = kind === "AgentMessageEvent";
    const error = method === "error" || kind === "ErrorEvent";
    const label = kind === "ObservationEvent" ? "Result"
      : codex ? "Update" : kind;
    rows.push({
      key: JSON.stringify([kind, id, time]), id, time, text, label,
      kind: error ? "error" : message ? "message" : "event",
    });
  }
  return rows.filter(row => (row.kind !== "message" && row.kind !== "plan") || row.text.trim())
    .map(row => ({ ...row, text: displayText(row.text), label: displayText(row.label) }));
}

function eventDisplaySummary(event: RunEvent): string {
  const payloadText = eventPayloadText(event);
  if (payloadText && isGenericEventSummary(event)) {
    return payloadText;
  }
  if (isGenericEventSummary(event)) {
    return "";
  }
  if (event.kind === "ActionEvent" && payloadText && payloadText !== event.summary) {
    return `${event.summary}: ${payloadText}`;
  }
  return event.summary;
}

function isGenericEventSummary(event: RunEvent): boolean {
  const summary = event.summary.trim().toLowerCase();
  return summary === ""
    || summary === event.kind.toLowerCase()
    || summary === "action"
    || summary === "tool call"
    || summary === "tool result";
}

function eventPayloadText(event: RunEvent): string | null {
  const payloads = [event.payload, event.raw_payload];
  for (const payload of payloads) {
    const text = actionPayloadText(payload) ?? observationPayloadText(payload);
    if (text) {
      return text;
    }
  }
  return null;
}

function actionPayloadText(value: unknown): string | null {
  const record = objectRecord(value);
  if (!record) {
    return null;
  }
  const action = objectRecord(record.action);
  const argumentsRecord = objectRecord(record.arguments);
  const summary = stringField(record, "summary");
  const tool = stringField(record, "tool_name") ?? stringField(action, "tool_name");
  const detail = stringField(record, "message")
    ?? stringField(action, "message")
    ?? stringField(record, "command")
    ?? stringField(action, "command")
    ?? stringField(argumentsRecord, "command");

  if (summary && detail && summary !== detail) {
    return `${summary}: ${detail}`;
  }
  if (detail && tool && detail !== tool) {
    return `${tool}: ${detail}`;
  }
  return detail ?? summary ?? tool ?? null;
}

function observationPayloadText(value: unknown): string | null {
  const record = objectRecord(value);
  if (!record) {
    return null;
  }
  const observation = objectRecord(record.observation);
  const content = stringField(record, "content") ?? stringField(observation, "content");
  const preview = stringField(record, "preview") ?? stringField(record, "summary");
  const tool = stringField(record, "tool_name") ?? stringField(observation, "tool_name");
  return content ?? preview ?? tool ?? null;
}

function objectRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function stringField(record: Record<string, unknown> | null, field: string): string | null {
  const value = record?.[field];
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

type Fields = Record<string, unknown>;

function textBlocks(value: unknown): string {
  if (typeof value === "string") return value;
  if (!Array.isArray(value)) return "";
  return value.map(entry => {
    const block = objectRecord(entry);
    // ACP nests text under a content block. Other variants include images,
    // embedded resources and full file diffs, which belong outside Activity.
    const part = block?.type === "content" ? objectRecord(block.content) : block;
    return (!part?.type || part.type === "text") && typeof part?.text === "string" ? part.text : "";
  }).join("");
}

// Only project presentation fields. In particular, never format rawInput,
// rawOutput, reasoning blocks, or agent configuration as transcript text.
function displayText(value: string): string {
  const bounded = value.length > 8192 ? value.slice(0, 8192) + "…" : value;
  return bounded
    .replace(/\b(authorization\s*[:=]\s*|bearer\s+)[^\n]+/gi, "$1[redacted]")
    .replace(/\b((?:api[_-]?key|(?:access_|refresh_)?token|password|secret|client_secret)["']?\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s,}]+)/gi, "$1[redacted]");
}

function makeRow(event: RunEvent, kind: ActivityKind, key: string): Activity {
  return { key, id: event.event_id, kind, time: event.happened_at, text: "", label: "" };
}

function updateTool(row: Activity, status: string | null, code: unknown): void {
  if (typeof code === "number") row.exitCode = code;
  if (status === "failed" || (row.exitCode ?? 0) !== 0) row.status = "failed";
  else if (status === "completed") row.status = "done";
  else if (status === "cancelled") row.status = "stopped";
  else row.status = "running";
}

function acpActivity(event: RunEvent, data: Fields, rows: Activity[], items: Map<string, Activity>): void {
  const generation = /^acp-(\d+)-/.exec(event.event_id)?.[1] ?? "";
  const group = (type: string, id: string, kind: ActivityKind): Activity => {
    const key = JSON.stringify(["acp", generation, type, id]);
    let row = items.get(key);
    if (!row) {
      row = makeRow(event, kind, key);
      items.set(key, row);
      rows.push(row);
    }
    row.time = event.happened_at;
    return row;
  };
  switch (event.kind) {
    case "acp.agent_message_chunk":
    case "acp.user_message_chunk": {
      const user = event.kind === "acp.user_message_chunk";
      const messageId = stringField(data, "messageId");
      const last = rows.at(-1);
      const previous = last?.anonymousStream === event.kind + generation ? last : undefined;
      const row = messageId ? group(event.kind, messageId, user ? "event" : "message")
        : previous ?? group(event.kind, event.event_id, user ? "event" : "message");
      if (!messageId) row.anonymousStream = event.kind + generation;
      if (user) row.label = "Prompt";
      // The summary contains exact text, including whitespace-only fragments.
      // A single scheduler record may already contain many consecutive frames.
      if (row.text.length < 8192) row.text += event.summary;
      break;
    }
    case "acp.tool_call":
    case "acp.tool_call_update": {
      const id = stringField(data, "toolCallId") ?? event.event_id;
      const row = group("tool", id, "tool");
      const type = stringField(data, "kind");
      const title = stringField(data, "title") ?? (event.summary === "ACP tool updated" ? "" : event.summary);
      if (title) row.label = title;
      if (type === "read") {
        row.verb = "read";
        row.label = row.label.replace(/^(Read|File)\s+/i, "");
      } else if (type === "execute") {
        row.kind = "command";
      } else if (type === "edit") {
        row.kind = "file";
      }
      const text = textBlocks(data.content);
      if (text) row.text = text.replace(/^```[^\n]*\n([\s\S]*)\n```\s*$/, "$1");
      updateTool(row, stringField(data, "status"), null);
      break;
    }
    case "acp.command_started":
    case "acp.command_finished": {
      const row = group("terminal", stringField(data, "command_id") ?? event.event_id, "command");
      row.label = stringField(data, "command") ?? row.label;
      updateTool(row, event.kind === "acp.command_finished" ? "completed" : "in_progress", data.exit_code);
      break;
    }
    case "acp.plan":
    case "acp.vendor_todos": {
      const entries = event.kind === "acp.plan" ? data.entries : data.todos;
      if (!Array.isArray(entries)) break;
      const row = group("plan", event.kind, "plan");
      row.text = entries.map(objectRecord).map(entry => {
        const content = stringField(entry, "content");
        const mark = entry?.status === "completed" ? "✓" : entry?.status === "in_progress" ? "→" : "○";
        return content ? mark + " " + content : "";
      }).filter(Boolean).join("\n");
      break;
    }
    case "acp.cursor_todo_saturation":
    case "acp.error": {
      const row = group("error", event.event_id, "error");
      row.text = event.summary;
      break;
    }
    // Usage, availability, config, callback polls, thoughts and opaque
    // session metadata remain accessible to diagnostics.
  }
}

function openHandsActivity(event: RunEvent, data: Fields, rows: Activity[], items: Map<string, Activity>): boolean {
  const { kind, event_id: id, summary } = event;
  if (kind === "ConversationStateUpdateEvent" || kind === "LLMCompletionLogEvent"
      || kind === "SystemPromptEvent" || kind === "TokenEvent") return true;
  if (kind === "StreamingDeltaEvent" || kind === "MessageEvent") {
    const delta = kind === "StreamingDeltaEvent";
    const role = stringField(data, "role") ?? stringField(objectRecord(data.llm_message), "role");
    const user = role === "user" || (!role && summary.startsWith("user: "));
    const text = delta ? (summary === kind ? "" : summary)
      : stringField(data, "preview") || textBlocks(data.content || objectRecord(data.llm_message)?.content)
        || summary.replace(/^(?:assistant|unknown|agent|user):\s*/, "");
    if (!text) return true;
    const previous = rows.at(-1);
    const pending = !user && previous?.anonymousStream === "StreamingDeltaEvent" ? previous : null;
    const row = pending ?? makeRow(event, user ? "event" : "message", "openhands-message-" + id);
    if (!pending) rows.push(row);
    if (user) row.label = "Prompt";
    // The durable assistant message supersedes its transient WebSocket text.
    row.anonymousStream = delta ? kind : undefined;
    row.text = delta ? row.text + text : text;
    return true;
  }
  if (kind === "ConversationErrorEvent") {
    rows.push({ ...makeRow(event, "error", "openhands-error-" + id), text: stringField(data, "message") ?? summary });
    return true;
  }
  const action = kind === "ActionEvent";
  if (!action && kind !== "ObservationEvent" && kind !== "AgentErrorEvent" && kind !== "UserRejectObservation") return false;
  if (kind === "AgentErrorEvent" || kind === "UserRejectObservation") {
    data = objectRecord(data.payload) ?? data;
  }
  const actionId = stringField(data, "action_id");
  const toolCall = stringField(data, "tool_call_id");
  // Old servers did not always include the action ID on observations.
  // Only an explicit correlation ID can join an action and a result.
  if (!action && !actionId && !toolCall) return false;
  const key = "openhands-action-" + (actionId ?? id);
  const toolKey = toolCall ? "openhands-tool-" + toolCall : null;
  let row = items.get(key) ?? (toolKey ? items.get(toolKey) : undefined);
  const tool = stringField(data, "tool_name");
  const command = stringField(data, "command") ?? stringField(objectRecord(data.arguments), "command")
    ?? stringField(objectRecord(data.action), "command");
  if (!row) {
    row = makeRow(event, command || tool === "terminal" ? "command" : "tool", key);
    rows.push(row);
  }
  items.set(key, row);
  if (toolKey) items.set(toolKey, row);
  if (action) {
    row.label = command ?? stringField(data, "message") ?? tool ?? eventDisplaySummary(event);
    if (row.status === undefined) row.status = "running";
  } else {
    row.label ||= tool ?? "";
    row.text = textBlocks(data.content) || stringField(data, "preview") || stringField(data, "error")
      || stringField(data, "rejection_reason") || summary;
    const failed = kind !== "ObservationEvent" || data.is_error === true;
    // A terminal soft timeout reports -1 while the process is still running.
    if (data.exit_code === -1 && !failed) row.status = "running";
    else updateTool(row, failed ? "failed" : "completed", data.exit_code);
  }
  return true;
}
