# OpenHands Agent-Server Integration

Each worker receives a scoped MCP server in its conversation configuration.
The shared process excludes memory credentials. With supervised memory
disabled the runner skips context generation. See [worker memory
setup](worker-memory.md).

## 1. Chosen integration surface

OpenSymphony integrates with the OpenHands SDK agent-server surface from Rust.

In scope:

- conversation create/get/send/run
- conversation interrupt, with pause as an older-server fallback only
- event search
- runtime event streaming over WebSocket
- workspace-aware conversation launch
- local supervised mode and external-server mode

Out of scope:

- `openhands serve`
- the web app Socket.IO protocol
- browser-oriented client integrations

## 2. Why OpenHands fits

OpenHands provides the execution-layer primitives Symphony needs:

- per-conversation workspace path
- provider-agnostic model configuration
- persistent conversations
- structured events
- background runs
- recoverable state over HTTP and WebSocket

OpenSymphony keeps all scheduling rules in Rust and uses OpenHands only as the
runtime substrate.

Operator snapshots label the requested execution scope separately from the
harness's effective containment. Trusted-host execution is reported honestly
and is not presented as workspace confinement.

## 3. Runtime modes

### Local supervised mode

The daemon launches one local OpenHands agent-server subprocess.

Use for:

- single-developer setup
- local experimentation
- CI smoke environments

Repository ownership:

- `tools/openhands-server/` owns the local package pin
- published `opensymphony` bundles those pinned files and materializes them into
  `~/.opensymphony/openhands-server` via `opensymphony install openhands`
- `run-local.sh` launches the pinned server
- the supervisor probes readiness before treating the server as usable

### External server mode

The daemon connects to an already-running agent-server at
`openhands.transport.base_url`.

Use for:

- pinned external integration tests
- future hosted deployments
- organization-managed runtime infrastructure

## 4. Startup contract

In supervised mode:

1. resolve launch command and environment
2. start the subprocess on loopback
3. probe readiness
4. create conversations with workflow-owned settings
5. reuse the server across issue runs

Rules:

- prefer real readiness probes over fixed sleeps
- do not silently adopt a foreign process as an owned child
- normalize local path-prefixed loopback targets before launch when needed

## 5. Workspace model

OpenSymphony uses one server with many issue-specific workspaces.

Each conversation request sets `workspace.working_dir` to the deterministic
issue workspace path. This preserves issue isolation without requiring a
separate server per issue.

For a repository-bound terminal task, that path is the published, verified
checkout generation, not the orchestrator repository or a staging directory.
The launch envelope records the checkout generation, target commit, instruction
provenance, harness/model profile, requested single-checkout scope, and the
truthful trusted-host process-`cwd` containment receipt. A compatible persisted
conversation may be reused only when its envelope matches; a mismatch is
rejected before attach.

For an eligible parent, `workspace.working_dir` is the non-Git parent execution
root. The conversation manifest binds the parent envelope to the OpenHands
conversation ID and records the complete relative checkout map with requested
`parent_multi_checkout` scope. Trusted local OpenHands runs report
`trusted_host`; the prompt and `cwd` do not claim filesystem sandboxing. The
full first prompt combines the generic parent lifecycle, optional verified
project-set integration instructions, parent task facts, the checkout map, and
repository instructions keyed by canonical repository ID.

When the local memory server issues a process-scoped worker grant, the grant
is also part of conversation compatibility. The agent-server create contract
does not provide a conversation MCP-config update operation, so a persisted
conversation with an old grant is superseded and recreated with the current
grant before it can receive another turn. The old conversation evidence is
retained until remote deletion succeeds. After daemon recovery, the
supervised grant registry is reconstructed, so OpenHands forces this
replacement path; ordinary in-process retries keep the existing conversation
and refreshed grant. A retained issue that reopens after an inactive, terminal,
or binding-superseded lifecycle receives the same one-time fresh-conversation
treatment, even though its checkout and repository may still be reusable.

If a recovered trigger-pending run receives `409 Conflict`, the adapter waits
for the active turn to stop, refreshes the recovered event baseline, and retries
`POST /run` on the same conversation;
the conflict alone does not prove that the recovered prompt was accepted.
Untrusted conversation envelopes are preserved as evidence but are never used
to retire a remote conversation. Codex evidence uses the workspace metadata
directory, while OpenHands evidence uses its configured persistence directory.
Malformed superseded-conversation evidence is a lifecycle error and is never
treated as an empty list that could overwrite prior evidence.
Condenser tool-matching recovery follows the same evidence rule: it preserves
the old manifest before creating a replacement, and clears that evidence only
after remote retirement succeeds.
When a newly created conversation fails the verified-checkout workspace
barrier before its primary manifest is written, its pending ownership record
is cleared only after remote retirement succeeds or equivalent superseded
evidence is durable; if both operations fail, the pending record remains for
restart recovery and later cleanup.
When the configured harness changes, daemon startup applies the same
run/envelope binding checks to pending OpenHands ownership before deciding
whether to initialize the OpenHands client and managed server. A valid pending
owner is promoted for recovery; stale or incompatible ownership is ignored.

## 6. Conversation model

Each issue gets a stable conversation manifest under:

```text
<issue_workspace>/.opensymphony/conversation.json
```

That manifest records enough data for:

- reattachment
- restart recovery
- debug reuse
- rehydration

The persisted OpenHands state directory is derived from the workflow-owned
conversation persistence settings inside the issue workspace.

In managed local mode, the OpenHands server's global conversation registry is
also scoped per target repo. OpenSymphony sets `OH_CONVERSATIONS_PATH` to:

```text
<tool_dir>/workspace/conversations/repos/<repo-key>/active
```

Before managed server startup, known terminal issue conversations from existing
workspace manifests move into the sibling `archived` store, and current Linear
candidate issues move into `active` from `archived` or the legacy flat store.
This startup migration is an isolated compatibility shim for pre repo-scoped
stores and can be removed after existing installs have aged out. It prevents the
managed server from eagerly resuming every historical conversation across all
repos during normal orchestration. `opensymphony debug <issue-id>` locates the
requested conversation in active or archived storage and starts the managed
server against that store before attaching.

The default managed-local startup window is 180 seconds. Debug-launched managed
servers suppress raw agent-server stderr during readiness so restored
conversation state does not flood the operator terminal before the debug
transcript renderer takes over.

## 7. Runtime contract

The internal `opensymphony_openhands` module owns:

- typed request/response models
- authenticated REST requests when needed
- WebSocket attach/reconcile/reconnect behavior
- ready-state detection
- issue session launch and reuse

The local `opensymphony run` worker keeps OpenHands attach and event-poll futures
off its shared routing stack. Attach runs in a cancellation-owned task, so an
aborted issue run also aborts its in-flight attach before it can report launch.

Harness interrupt uses `POST /api/conversations/{id}/interrupt` as the primary
mid-turn stop request. If an older agent-server returns a missing-route status
for that endpoint, the adapter falls back to `POST /api/conversations/{id}/pause`
and records that fallback in acknowledgement diagnostics. The adapter reports
acknowledgement only after it reattaches/reconciles runtime state and observes a
stopped conversation status such as `paused`, or after the configured readiness
timeout path records a timeout diagnostic.

For reused conversations that are already `queued` or `running`, the runtime now
surfaces launch metadata immediately after a successful attach so the
orchestrator can keep tracking the live worker while it waits for the previous
turn to settle. The same early launch reporting now also applies when a reused
conversation only reveals its active prior turn later through a `/run`
`409 Conflict`, after the attach-time mirror looked idle.

The orchestration layer should not need to know OpenHands wire details.

### Activity in the Inspector

Set `openhands.conversation.agent.llm.stream: true` for new API-key
conversations with a streaming provider. An existing conversation retains
its launch settings. Without token streaming, the Inspector still receives
messages, actions and observations.

The SDK supplies the message role in `llm_message.role` and the tool name on
the event envelope. The adapter retains the action ID, tool call ID, exit
code and error flag so the Inspector can pair parallel calls with their
results. A periodic token report updates the counters without replacing
recent activity.

### Subscription credential adapter

The pinned `openhands-sdk==1.24.0` exposes
`LLM.subscription_login(vendor="openai", model=..., auth_method=...)` for
ChatGPT/Codex subscription use. OpenSymphony's feature-gated
`openai_subscription` workflow mode does not implement an undocumented OAuth
flow itself. It expects the documented SDK browser or device-code login path, or
a hosted credential broker, to own refresh credentials and provide a short-lived
access token through the configured environment reference.

When that reference is present, OpenSymphony constructs the documented Codex LLM
shape for conversation creation: `model` normalized to `openai/<codex-model>`,
the ChatGPT Codex backend base URL, Codex headers, `store=false`, and streaming
enabled. The launch profile and manifests persist only environment-variable
names, auth-directory references, and credential hashes; raw access tokens and
refresh material are not persisted.

Credential bootstrap controls such as `auth_directory_env`, `auth_method`,
`open_browser`, and `force_login` are metadata for the SDK login step or a
future hosted credential broker. They are intentionally not forwarded as
agent-server conversation payload fields because the pinned SDK does not
document such fields on the conversation creation contract.

Codex app-server subscription readiness is separate from this OpenHands
auth-directory metadata. Local Codex runs report subscription readiness through
Codex CLI login checks, while the OpenHands auth-directory field remains scoped
to OpenHands SDK subscription bootstrap.

API-key OpenHands configuration remains independent. Existing workflows that use
`LLM_MODEL`, `LLM_API_KEY`, and `LLM_BASE_URL` continue through the default
`api_key` credential mode and do not need the subscription feature.

## 8. Tooling note

OpenSymphony no longer forwards workflow-owned Linear bridge configuration into
conversation creation.

Agent-side Linear operations now live entirely in the target repo’s checked-in
GraphQL helper assets and use `LINEAR_API_KEY` directly.

## 9. Validation

Important checks:

- `cargo test --test live_pinned_server`
- `cargo test --test issue_session_runner`
- `cargo test --test doctor`

When validating a local setup, confirm that:

- the configured OpenHands target is reachable
- a temp conversation can be created
- the WebSocket stream reaches readiness
- restart recovery reuses the stored conversation manifest correctly

## 10. Migration note

OpenSymphony 1.0.0 removed workflow-owned `openhands.mcp`. Older repos should
remove that block and rely on the repo-local Linear GraphQL helper assets
copied by `opensymphony init`.

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Each issue normally reuses one SDK conversation. The launcher supplies a full prompt for a new conversation and continuation guidance on resume.

**Verification.** Verify the conversation ID, workspace and first state update when attaching.

**Failure mode.** Resending the full task during recovery can duplicate an already submitted request.

[`crates/opensymphony-openhands/src/session.rs`](../crates/opensymphony-openhands/src/session.rs) · [PR #161](https://github.com/kumanday/OpenSymphony/pull/161) · [PR #155](https://github.com/kumanday/OpenSymphony/pull/155) · [PR #132](https://github.com/kumanday/OpenSymphony/pull/132)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
