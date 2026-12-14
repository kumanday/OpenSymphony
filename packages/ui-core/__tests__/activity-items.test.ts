import type { RunEvent } from "@opensymphony/gateway-schema";
import { conversation } from "../src/activity-items.js";

// The gateway numbers the most recent event first, even for a batch
// received in the same millisecond.
function activity(...events: [string, string, string, unknown?][]) {
  const page: RunEvent[] = events.reverse().map(([kind, id, summary, payload], index) => ({
    kind, event_id: id, summary, payload, sequence: index + 1, happened_at: "2026-12-14T08:00:00Z",
  }));
  return conversation(page);
}

describe("OpenHands activity", () => {
  it("pairs parallel actions by ID and replaces streamed text with the durable reply", () => {
    const rows = activity(
      ["routing.decision", "route", "details"],
      ["SystemPromptEvent", "system", "PRIVATE"],
      ["MessageEvent", "user", "user: Check the files", { role: "user", preview: "Check the files" }],
      ["ActionEvent", "first", "action", { action_id: "first", tool_call_id: "t1", tool_name: "terminal", command: "npm test" }],
      ["ActionEvent", "second", "action", { action_id: "second", tool_call_id: "t2", tool_name: "terminal", command: "ls" }],
      ["ObservationEvent", "b", "result", { tool_call_id: "t2", exit_code: 0, content: [{ type: "text", text: "src" }] }],
      ["ObservationEvent", "a", "result", { action_id: "first", exit_code: 2, preview: "failed" }],
      ["StreamingDeltaEvent", "x", "Som"],
      ["LLMCompletionLogEvent", "llm", "internal"],
      ["StreamingDeltaEvent", "y", "ething"],
      ["ConversationStateUpdateEvent", "s", "status: running"],
      ["MessageEvent", "final", "assistant: Something failed.", { role: "assistant", preview: "Something failed." }],
    );
    expect(rows.map(row => row.kind)).toEqual(["event", "command", "command", "message"]);
    expect(rows[0]).toMatchObject({ label: "Prompt", text: "Check the files" });
    expect(rows[1]).toMatchObject({ label: "npm test", status: "failed", text: "failed", exitCode: 2 });
    expect(rows[2]).toMatchObject({ label: "ls", status: "done", text: "src" });
    expect(rows[3]).toMatchObject({ id: "x", text: "Something failed." });
  });

  it("renders visible chunks, handles soft timeouts and keeps tool errors distinct", () => {
    const rows = activity(
      ["ActionEvent", "one", "action", { tool_call_id: "t", command: "check" }],
      ["ObservationEvent", "part", "result", { action_id: "one", exit_code: -1, preview: "waiting" }],
      ["ActionEvent", "two", "action", { tool_call_id: "u", tool_name: "editor" }],
      ["AgentErrorEvent", "error", "AgentErrorEvent", { payload: { tool_call_id: "u", error: "No file" } }],
      ["StreamingDeltaEvent", "delta", "File"],
      ["StreamingDeltaEvent", "delta2", " missing"],
    );
    expect(rows[0]).toMatchObject({ status: "running", text: "waiting" });
    expect(rows[1]).toMatchObject({ status: "failed", text: "No file" });
    expect(rows[2].text).toBe("File missing");
  });
});

describe("Agent Client Protocol activity", () => {
  it.each([
    ["Claude Code", "Read File", "Read activity-sample.txt", "```\n1\torchid-73\n```", "1\torchid-73"],
    ["Antigravity", "File activity-sample.txt", "File activity-sample.txt", "Showing lines 1-1 of 1\n1: orchid-73", "Showing lines 1-1 of 1\n1: orchid-73"],
  ])("merges %s read updates and renders only the supplied display result", (_, initial, title, text, expected) => {
    const tool = { toolCallId: "call", kind: "read", rawInput: "PRIVATE", rawOutput: "PRIVATE" };
    const rows = activity(
      ["acp.tool_call", "acp-1-1", initial, { ...tool, status: "pending", title: initial }],
      ["acp.tool_call_update", "acp-1-2", title, { ...tool, status: "in_progress", title }],
      ["acp.callback_activity", "acp-1-3", "polled"],
      ["acp.tool_call_update", "acp-1-4", title, { ...tool, status: "completed", title,
        content: [{ type: "content", content: { type: "text", text } }, { type: "resource", text: "PRIVATE" }] }],
      ["acp.agent_thought_chunk", "acp-1-5", "PRIVATE"],
      ["acp.agent_message_chunk", "acp-1-6", "or", { messageId: "m" }],
      ["acp.usage_update", "acp-1-7", "cost"],
      ["acp.agent_message_chunk", "acp-1-8", "chid-73", { messageId: "m" }],
      ["acp.turn_usage", "acp-1-9", "usage"],
    );
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ verb: "read", label: "activity-sample.txt", status: "done", text: expected });
    expect(rows[1]).toMatchObject({ kind: "message", text: "orchid-73" });
    expect(JSON.stringify(rows)).not.toContain("PRIVATE");
  });

  it("separates generations, merges plan revisions and preserves whitespace without a message ID", () => {
    const rows = activity(
      ["acp.plan", "acp-1-1", "plan", { entries: [{ content: "Check", status: "in_progress" }] }],
      ["acp.command_started", "acp-1-2", "start", { command_id: "cmd", command: "test token=private" }],
      ["acp.command_finished", "acp-1-3", "end", { command_id: "cmd", exit_code: 1 }],
      ["acp.plan", "acp-1-4", "plan", { entries: [{ content: "Check", status: "completed" }] }],
      ["acp.agent_message_chunk", "acp-1-5", "Code"],
      ["acp.agent_message_chunk", "acp-1-6", "\n  "],
      ["acp.agent_message_chunk", "acp-1-7", "x = 1"],
      ["acp.agent_message_chunk", "acp-2-1", "Restarted"],
      ["acp.command_started", "acp-2-2", "start", { command_id: "cmd", command: "ls" }],
    );
    expect(rows).toHaveLength(5);
    expect(rows[0].text).toBe("✓ Check");
    expect(rows[1]).toMatchObject({ label: "test token=[redacted]", status: "failed", exitCode: 1 });
    expect(rows[2].text).toBe("Code\n  x = 1");
    expect(rows[3].text).toBe("Restarted");
    expect(rows[4]).toMatchObject({ label: "ls", status: "running" });
  });
});
