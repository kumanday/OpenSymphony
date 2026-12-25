# Sources and Trust Notes

This file lists the primary references that define the intended behavior for OpenSymphony.

## Trust order

1. OpenAI Symphony `SPEC.md`
2. OpenHands SDK agent-server documentation
3. OpenHands SDK source for `RemoteConversation` when the docs do not state wire-level details clearly
4. FrankenTUI repository documentation
5. User-provided findings file for prior research and framing

## Primary references

### Symphony

- Repository: `https://github.com/openai/symphony`
- Spec: `https://github.com/openai/symphony/blob/main/SPEC.md`

Use these for:

- system goals and non-goals
- orchestration state machine
- workspace invariants
- `WORKFLOW.md` contract
- retry and reconciliation behavior
- optional status-surface boundary

### OpenHands SDK agent-server

Pinned for the current local-MVP implementation branch:

- SDK release: `v1.24.0`
- Release date: `2026-05-27`
- Release notes:
  `https://github.com/OpenHands/software-agent-sdk/releases/tag/v1.24.0`
- Local tooling pin location:
  `tools/openhands-server/`
  Published `opensymphony` embeds this bundle for
  `opensymphony install openhands`.

- Local server guide:
  `https://docs.openhands.dev/sdk/guides/agent-server/local-server`
- Agent-server architecture:
  `https://docs.openhands.dev/sdk/arch/agent-server`
- Agent-server overview:
  `https://docs.openhands.dev/sdk/guides/agent-server/overview`
- Workspace architecture:
  `https://docs.openhands.dev/sdk/arch/workspace`
- Start conversation:
  `https://docs.openhands.dev/sdk/guides/agent-server/api-reference/conversations/start-conversation`
- Get conversation:
  `https://docs.openhands.dev/sdk/guides/agent-server/api-reference/conversations/get-conversation`
- Run conversation:
  `https://docs.openhands.dev/sdk/guides/agent-server/api-reference/conversations/run-conversation`
- Search conversation events:
  `https://docs.openhands.dev/sdk/guides/agent-server/api-reference/events/search-conversation-events`
- Event API reference:
  `https://docs.openhands.dev/sdk/api-reference/openhands.sdk.event`

Use these for:

- local no-Docker development pattern
- per-conversation `workspace.working_dir`
- REST endpoints and payload shapes
- event model
- `ConversationStateUpdateEvent`
- `LLMCompletionLogEvent`
- local vs remote workspace tradeoffs

### OpenHands source used for wire-level clarifications

- `remote_conversation.py`:
  `https://github.com/OpenHands/software-agent-sdk/blob/main/openhands-sdk/openhands/sdk/conversation/impl/remote_conversation.py`

Use this source only for details that are underspecified or absent in the docs, such as:

- current WebSocket URL shape
- readiness barrier behavior
- reconciliation timing
- dedupe and ordering strategy
- reconnect backoff pattern
- current query-param auth fallback
- current `tool_module_qualnames` and `agent_definitions` forwarding in the start-conversation payload

Pinned implementation source:

- release: `v1.24.0`
- server entrypoint: `openhands-agent-server/openhands/agent_server/__main__.py`
- API router: `openhands-agent-server/openhands/agent_server/api.py`
- WebSocket router: `openhands-agent-server/openhands/agent_server/sockets.py`
- server readiness endpoints: `openhands-agent-server/openhands/agent_server/server_details_router.py`

Re-validate all wire-level assumptions against that pinned version before changing the adapter contract.

### OpenHands release notes

- SDK releases:
  `https://github.com/OpenHands/software-agent-sdk/releases`

Use release notes to track:

- API changes
- WebSocket auth changes
- event-model additions
- compatibility risks across versions

### Pinned OpenHands version notes

As of 2026-06-02, this repository pins:

- `openhands-agent-server==1.24.0`
- `openhands-sdk==1.24.0`
- `openhands-tools==1.24.0`
- `openhands-workspace==1.24.0`
- release tag `v1.24.0`
- Python `3.13.12` for the repo-local server environment

Validation sources for this pin:

- PyPI project:
  `https://pypi.org/project/openhands-agent-server/1.24.0/`
- GitHub release:
  `https://github.com/OpenHands/software-agent-sdk/releases/tag/v1.24.0`

The current local supervisor assumptions validated against this pin are:

- the server still starts with `python -m openhands.agent_server`
- the CLI still accepts `--host` and `--port`
- the default bind host remains broader than loopback, so OpenSymphony keeps the
  loopback-only wrapper
- REST auth uses the `X-Session-API-Key` header when session API keys are configured
- the SDK remote client still defaults WebSocket auth to the `session_api_key`
  query parameter when an API key is present
- the server also accepts WebSocket header auth, with query-param auth taking
  precedence when both are present
- `ConversationCreateRequest.agent.mcp_config` is sent on conversation creation
  using the top-level `mcpServers` map, with each server carrying its `url` and
  optional `headers`; the pinned REST surface has no MCP-config update
  operation, so a changed worker grant requires a fresh conversation
- `openhands-sdk==1.24.0` exposes
  `LLM.subscription_login(vendor, model, force_login, open_browser, auth_method,
  **llm_kwargs)` for OpenAI ChatGPT/Codex subscription login. Its OpenAI path
  constructs an `LLM` with `model="openai/<codex-model>"`,
  `base_url="https://chatgpt.com/backend-api/codex"`, the OAuth access token as
  the LLM API key, Codex headers, `litellm_extra_body.store=false`, and
  streaming enabled.
- OpenSymphony accepts any non-empty bare model name or `openai/...` model name
  in subscription mode so newer pinned SDK releases can add Codex-capable models
  without a Rust whitelist change. Non-OpenAI provider prefixes remain rejected.

When bumping this version, re-validate the launch surface, readiness probe, HTTP
contract assumptions, and WebSocket notes before changing the repo pin.

### OpenHands skills and context loading

- Agent skills guide:
  `https://docs.openhands.dev/sdk/guides/skill`
- General skills overview:
  `https://docs.openhands.dev/overview/skills`
- Repository agent guidance:
  `https://docs.openhands.dev/overview/skills/repo`

Use these for:

- repo-root `AGENTS.md`
- project skill loading
- `.agents/skills/` conventions

### OpenHands PR review workflow

- Workflow:
  `.github/workflows/ai-pr-review.yml`
- Extensions repository:
  `https://github.com/OpenHands/extensions`
- PR review action pin:
  `75e39288f6c2366b75cf290441da06e187395f63`

Use this pin for the automated advisory AI PR review workflow. The review
action installs the current `openhands-sdk` package at runtime, so the action
pin must remain compatible with the SDK's current project-skill loading API.
Re-validate the action import path and repository skill loading behavior before
changing the pin.

### Claude Code review workflow

- Bundled workflow:
  `crates/opensymphony-cli/src/claude_code_review.yml`
- Action repository:
  `https://github.com/anthropics/claude-code-action`
- Action pin (v1.0.298):
  `bbf0250c9672175517039bce8e01e0ec1dfc7b23`

Before changing the pin, check that a `labeled` event with a prompt still runs,
that `github_token` still bypasses the Claude GitHub App, and that
`--json-schema` still sets the `structured_output` output. When the bundled
workflow, `review_gate.py` or `review-gated-auto-merge.yml` changes, add the
SHA-256 of the last released version to `earlier` in
`crates/opensymphony-cli/src/auto_merge.rs`, so installed copies can be upgraded.

### OpenHands sandboxing

- Process sandbox:
  `https://docs.openhands.dev/openhands/usage/sandboxes/process`
- Sandbox overview:
  `https://docs.openhands.dev/openhands/usage/sandboxes/overview`

Use these for:

- local trusted-mode safety posture
- later hardening discussions
- documentation of host-access risk

### FrankenTUI

- Repository:
  `https://github.com/Dicklesworthstone/frankentui`

Use this for:

- inline mode assumptions
- diff-based rendering model
- pane workspace capabilities
- current dependency strategy

## Sources that are intentionally out of scope for the MVP runtime contract

These documents are useful for understanding the broader OpenHands product, but they are not the protocol contract for OpenSymphony's local MVP runtime adapter:

- OpenHands web-app Socket.IO WebSocket docs
- `openhands serve` GUI server docs
- ACP client protocols
- web-app REST docs that are not part of the SDK agent-server surface

## User-provided findings incorporated here

User file:

- `/mnt/data/symphony-design-opencode-analysis.md`

Key takeaways carried forward:

- Symphony should be treated as a harness-agnostic orchestration design.
- Workspace, retry, reconciliation, and tracker semantics stay Symphony-owned.
- Session-oriented harness integration is the right abstraction.
- Real-time runtime streaming is important enough to build in early rather than retrofit later.

## ACP executable client baseline

The client pins [`agent-client-protocol` 2.2.0](https://crates.io/crates/agent-client-protocol/2.2.0)
and [`agent-client-protocol-schema` 1.9.1](https://crates.io/crates/agent-client-protocol-schema/1.9.1).
The released SDK records source commit
[`2a78849d3eb3dcb140dade3b8fc938cf1e2b9ce5`](https://github.com/agentclientprotocol/rust-sdk/tree/2a78849d3eb3dcb140dade3b8fc938cf1e2b9ce5).
These package versions are distinct from negotiated ACP wire version 1.
The implementation uses the SDK's `Lines` transport, `Client` builder, typed v1
setup requests, raw SDK prompt response decoding for future stop reasons, and
ordered `Dispatch` handler. ACP v2 features are disabled.
Windows process ownership uses the safe Job Object API from
[`process-wrap` 10.0.0](https://docs.rs/process-wrap/10.0.0/process_wrap/):
`JobObject` assigns the suspended child before resuming it, and `KillOnDrop`
terminates descendants when ownership ends.

Wire authority: [v1 initialization](https://agentclientprotocol.com/protocol/v1/initialization),
[v1 prompt/cancel lifecycle](https://agentclientprotocol.com/protocol/v1/prompt-turn),
and [v1 transports](https://agentclientprotocol.com/protocol/v1/transports).
Client facilities follow the [v1 filesystem](https://agentclientprotocol.com/protocol/v1/file-system),
[v1 terminals](https://agentclientprotocol.com/protocol/v1/terminals),
[v1 session config options](https://agentclientprotocol.com/protocol/v1/session-config-options)
and [v1 MCP attachments](https://agentclientprotocol.com/protocol/v1/session-setup)
contracts. Optional callback fields use strict local deserialization so malformed
line, cwd, environment and output limits cannot silently become defaults.
Implementation and tests are in `crates/opensymphony-acp/src/` and `tests/acp.rs`.

Windows callback path ownership uses documented [CreateFile sharing and reparse
flags](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew)
through [Rust OpenOptionsExt](https://doc.rust-lang.org/std/os/windows/fs/trait.OpenOptionsExt.html).
No-follow handles are checked before mutation, and ancestor handles exclude
write/delete sharing until file I/O or terminal spawn finishes.

## ACP vendor pins and observed contract

The [live qualification report](acp-live-qualification.md) pins Cursor CLI
`2026.09.08-6caf4ff` and Devin CLI `3000.10.21 (611c1cba)` as observed on
2026-09-25. Both negotiated ACP v1 over local stdio and advertised
`loadSession`; neither advertised `resumeSession`. Devin emitted configuration
updates before `session/new` replied. These are observed runtime contracts,
not assumptions about newer CLI releases. Re-run the ignored tests and revise
the pin before claiming another version. The supported Cursor extension shapes
and response observations are in [ACP extension
evidence](acp-extension-evidence.md).

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The Symphony specification defines scheduling behavior. The pinned SDK contract defines how OpenHands events arrive.

**Verification.** Compare a wire fixture with the pinned event fields before changing a decoder.

**Failure mode.** An example from a different OpenHands server can use an incompatible transport.

[`docs/websocket-runtime.md`](../docs/websocket-runtime.md) · [PR #231](https://github.com/kumanday/OpenSymphony/pull/231) · [PR #55](https://github.com/kumanday/OpenSymphony/pull/55) · [PR #52](https://github.com/kumanday/OpenSymphony/pull/52)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
