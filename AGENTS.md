# AGENTS.md

## Mission

Build OpenSymphony as a Rust implementation of the Symphony service specification using OpenHands agent-server for execution and FrankenTUI for the optional terminal UI.

This repository is an orchestrator. It is not a chat app, not a general workflow engine, and not a thin wrapper around OpenHands.

## Authority order

When sources disagree, use this order:

1. upstream `openai/symphony` `SPEC.md`
2. pinned OpenHands SDK agent-server docs and the wire-contract notes in `docs/websocket-runtime.md`
3. this repository's `docs/`
4. the task file currently being implemented
5. local code comments and tests

Do not silently invent behavior when the upstream spec or chosen integration contract is explicit.

## Hard invariants

### Orchestration

- The Rust orchestrator is the sole authority over scheduling state.
- Workers report events and outcomes to the orchestrator.
- No background task may mutate scheduling state except through orchestrator-owned commands or messages.
- Tracker polling remains required even though agent runtime updates use WebSockets.

### Workspace safety

- Every issue maps to exactly one sanitized workspace key.
- Workspace paths must remain inside the configured workspace root.
- The agent runtime must execute with `cwd == issue_workspace_path`.
- Never run agent code in the orchestrator repository root, temp root, or an unsanitized path.

### OpenHands integration

- Target the SDK agent-server HTTP and WebSocket contract.
- Do not implement against `openhands serve`.
- Do not implement against the web-app Socket.IO protocol.
- Operations are REST. Runtime streaming is WebSocket.
- The WebSocket readiness barrier is the first `ConversationStateUpdateEvent`.
- Always reconcile events after WebSocket readiness and after reconnect.
- Harness interrupts for OpenHands-backed runs use
  `POST /api/conversations/{conversation_id}/interrupt` as the primary
  mid-turn stop request. Use `POST /api/conversations/{conversation_id}/pause`
  only as an older-server fallback when `/interrupt` is unavailable, and record
  that fallback in diagnostics. Report acknowledgement only after
  attach/reconcile observes a stopped state such as `paused`, or after the
  configured timeout path records a timeout diagnostic.
- One OpenHands conversation is reused per issue by default.
- A fresh conversation gets the full workflow prompt. A resumed conversation gets continuation guidance only.
- Local MVP uses one local agent-server subprocess shared across issues, not one server per issue.
- Local MVP does not require Docker per workspace.
- OpenHands subscription credentials are feature-gated behind
  `openhands-subscription-credentials`. In `openai_subscription` mode, workflow
  config stores environment-variable names and credential-bootstrap metadata
  (`auth_directory_env`, `auth_method`, `open_browser`, `force_login`), while the
  conversation request resolves only the short-lived access token reference and
  optional account identity header. Do not persist raw OAuth tokens, refresh
  material, or resolved account identifiers in manifests or debug output.

### Tracker contract

- The orchestrator reads Linear directly.
- Tracker writes are done by agent-side GraphQL helpers and checked-in query assets unless a future operator API explicitly documents otherwise.
- Scheduler correctness must not depend on agent-side tracker writes succeeding.

### UI separation

- FrankenTUI is optional.
- The daemon must remain correct without any UI attached.
- The UI consumes the control-plane snapshot and event stream only.
- UI code must not reach into orchestrator internals directly.
- Graph-visualization work (knowledge graph, task graph arrows) iterates
  against the shared fixtures and desktop `?fixtures` workbench described in
  `docs/graph-view.md` ("Graph visualization workbench"). Do not recreate
  ad-hoc demo data; extend `packages/graph/src/viz-fixture.ts` and
  `packages/api-client/src/graph-viz-demo.ts` instead, and keep the scene
  math covered by `packages/ui-core/__tests__/knowledge-graph-scene.test.ts`
  (including the THREE.js projection-parity test).

### CLI surface

- `opensymphony run` is the real local orchestrator entrypoint.
- `opensymphony daemon` is demo-only and exists for smoke tests or UI-focused development.
- When documenting, validating, or operating the system, prefer `opensymphony run` unless the task is specifically about the demo control-plane publisher.
- `opensymphony app` and the visible alias `opensymphony desktop` are the
  lazy desktop bundle installer/launcher path. They must remain separate from
  the execution-plane `opensymphony run` entrypoint.
- The desktop launcher caches verified bundles under
  `~/.opensymphony/desktop/<version>/` and uses a bundle manifest containing
  version, platform, architecture, relative executable path, and executable
  SHA-256 checksum. Local materialization must not add Tauri, npm, or platform
  desktop build dependencies to the default Cargo install.
- `opensymphony memory export-okf --visibility public|private [--output DIR]`
  exports a directory OKF bundle. Public export skips private concepts, runs
  public redaction checks through OKF lint, stages output before promotion, and
  requires the output directory to be new or empty.
- `opensymphony memory import-okf <bundle-root> [--force]` imports a
  repo-contained, non-overlapping directory OKF bundle into the configured
  memory root while preserving unknown concept types and frontmatter fields. It
  preflights target conflicts before copying and does not overwrite existing
  Markdown files unless `--force` is supplied. Import is not transactional after
  preflight: a write or reindex failure can leave already-copied Markdown files,
  so document recovery guidance in `docs/memory.md` when changing this path.

## Design rules

### Keep boundaries explicit

Preferred crate and trait boundaries:

- `opensymphony-domain`
- `opensymphony-workflow`
- `opensymphony-workspace`
- `opensymphony-linear`
- `opensymphony-openhands`
- `opensymphony-codex`
- `opensymphony-acp`
- `opensymphony-orchestrator`
- `opensymphony-control`
- `opensymphony-cli`
- `opensymphony-tui`
- `opensymphony-testkit`

Add new crates only when there is a clear ownership boundary.

OpenSymphony publishes as a single `opensymphony` crate. The `crates/opensymphony-*`
directories are internal source-module boundaries, not independently packaged
Cargo crates. They should be included from the root crate with `#[path = ...]`
module declarations and should not have their own `Cargo.toml` files or appear
as `[workspace].members` unless the user explicitly approves splitting the
project into multiple published packages.

### Prefer actor ownership over shared locks

The orchestrator should own mutable runtime state in one async task.

Use channels and message passing for worker reports, retries, and control-plane publication.

Avoid spreading `Arc<Mutex<...>>` through the daemon.

### Keep the WebSocket client resilient

The runtime client must:

- connect after conversation creation
- wait for readiness
- reconcile the REST event backlog
- deduplicate by event ID
- preserve timestamp order
- reconnect with bounded exponential backoff
- refresh cached state after reconnect

### Keep harness capability discovery public

- Public harness metadata belongs in `opensymphony-gateway-schema::capability::HarnessCapability` and the `/api/v1/capabilities` response.
- Use stable harness kind strings such as `openhands_agent_server`, `codex_app_server`, `acp`, and `rust_native`; do not expose private adapter type names to clients.
- Concrete harness adapters should implement the domain `HarnessAdapter` capability boundary and keep OpenHands, Codex, or future in-process protocol details inside their adapter modules.
- Future or experimental harnesses may be advertised as unavailable capability entries, but their feature gaps must be explicit.
- When changing harness capability discovery, update gateway schema round-trip tests, the gateway capabilities endpoint test, adapter-boundary tests, and `docs/harness-adapter-compatibility.md`.

The ACP harness uses named profiles through the production `opensymphony run`
worker backend and the retained `opensymphony_acp::SessionHost`. Keep protocol
ownership inside that module and scheduling decisions in the orchestrator.
Persist the selected profile and route for recovery; never replay an uncertain
submission. ACP-only execution must not start an OpenHands server. Public ACP
capabilities distinguish adapter support, profile preflight and negotiated run
support; see `docs/harness-adapter-compatibility.md`.

The local Codex app-server harness uses the `opensymphony_codex` internal module
boundary and is advertised as an available local stdio capability. Keep Codex
app-server launch, JSON-RPC lifecycle, event-normalization, generated-contract,
and benchmark evidence documented in `docs/codex-app-server-harness.md`. The old
`codex-app-server-prototype` Cargo feature has been removed; local stdio harness
capability must stay available in normal builds. Do not advertise hosted worker
pools, remote routing, or loopback WebSocket as production-ready until those
paths have their own hardening evidence.

### Preserve forward compatibility

OpenHands event schemas can evolve. Implement:

- typed decoding for known high-value events
- raw JSON retention for unknown events
- compatibility tests against the pinned version
- version notes in `docs/sources.md`

### Keep OKF memory compatibility local to memory

OKF bundle parsing, legacy capsule mapping, bundle-relative path validation, and
unknown frontmatter preservation belong in `opensymphony-memory`. Keep the
logical bundle layout and migration model documented in `docs/memory.md` and
`docs/specs/okf-memory-spec.md`. Do not move the durable `.opensymphony/memory/` store
to the final OKF layout unless a task explicitly includes that migration.

### Keep memory code intelligence AST-first and fallback-safe

`memory.context --include-code-intel` uses the Tree-sitter provider first for
supported requested Rust paths, then falls back to `CodebaseAnalyzer` for
unsupported languages, parser diagnostics, oversized files, and empty-path
repository summaries. Mixed supported and unsupported requests should keep both
AST evidence and fallback trace visibility without changing the public
`memory.context` contract. The memory MCP server may expose read-only
`code.ast.status`, `code.ast.outline`, `code.ast.symbols`,
`code.ast.references`, `code.ast.query`, `code.ast.context`, and
`code.ast.diagnostics` tools only when `code_intel.enabled` and
`code_intel.ast.enabled` are true. These tools are evidence APIs, not edit APIs:
keep path containment, file/match/capture limits, parser/query-pack/source
citations, and trace output intact. `code.ast.query` is local read-only by
default and becomes admin-gated whenever a memory admin token is configured.
The rendered code-intelligence provider trait and provider artifact types live in
`opensymphony_code_intel`; memory keeps its legacy `CodeIntelIndex` and
`CodeIntelArtifact` compatibility surface as an adapter around the provider
contract and converts provider errors for `memory.context`, but AST/composite
providers must not import memory internals.

### Separate Symphony hooks from OpenHands hooks

Symphony workspace hooks:

- `after_create`
- `before_run`
- `after_run`
- `before_remove`

These are owned by OpenSymphony.

OpenHands hook configuration such as `pre_tool_use` is a separate, optional agent runtime feature. Do not conflate them.

## Local safety posture

The local MVP is a trusted-environment mode.

- Expect host filesystem access.
- Expect host process execution.
- Do not overstate isolation.
- Harden later for hosted mode with remote or container-backed workspaces.
- Document risky defaults clearly in `README.md` and `docs/operations.md`.

## Coding standards

- Rust 1.97.1 toolchain
- `cargo fmt` clean
- `clippy` clean under repo lints
- explicit error enums with context
- structured logs, not ad hoc print-only debugging
- `tokio` cancellation handled deliberately
- serde models for all external payloads
- integration code isolated inside `opensymphony-openhands`
- no direct OpenHands protocol types leaking into orchestrator core types

### Validation before pushing

Keep OpenSymphony-specific checks here. `opensymphony update` refreshes the
shared push skill from `OpenSymphony-template`.

- Always run `git diff --check`.
- For Rust changes, run `cargo check --locked`, the relevant
  `cargo test --locked` cases and `cargo clippy --locked --all-targets -- -D warnings`.
- For frontend or TypeScript changes, run `npm run type-check` and the focused
  Jest tests and builds for the affected packages.
- For documentation-only changes, run the relevant parser or linter, or
  explain why `git diff --check` is sufficient.

### Developer build acceleration

The Rust bindings and native LadybugDB library must use the same release.
The workspace pins `LBUG_VERSION=0.23.1`. Use `cargo check`, `cargo test`
and `cargo clippy --all-targets -- -D warnings`. For reproducible offline
builds set `LBUG_LIBRARY_DIR` and `LBUG_INCLUDE_DIR` to the verified static
library and headers. Keep the offline v3 extractor outside the product package.
For any release version bump, keep the root crate and desktop app metadata in
lock-step before tagging or publishing, including `apps/desktop/package.json`,
`apps/desktop/src-tauri/Cargo.toml`, `apps/desktop/src-tauri/Cargo.lock`, and
`apps/desktop/src-tauri/tauri.conf.json`; verify the parity guard with
`npm run package:release --workspace=@opensymphony/desktop -- --dry-run`.

## Required tests by subsystem

### Workflow and config

- front matter parsing
- strict template rendering failure modes
- env indirection
- extension namespace validation
- path normalization

### Workspace

- identifier sanitization
- containment checks
- hook timeout handling
- create and reuse semantics
- terminal cleanup behavior

### OpenHands runtime

- conversation create payload
- event send and run trigger
- WebSocket readiness
- event reconciliation
- out-of-order event ordering
- reconnect and replay
- terminal `execution_status` detection
- conversation reuse and reset paths

### Orchestrator

- candidate sorting
- active vs terminal reconciliation
- bounded concurrency
- normal continuation retry
- failure backoff
- stall detection
- restart recovery

### Control plane and TUI

- snapshot derivation
- control-plane API serialization
- no daemon mutation from UI
- pane layout state
- log and event rendering

## Change-management rules

When changing behavior in any of these files, update the corresponding docs in the same change:

- `docs/architecture.md`
- `docs/configuration.md`
- `docs/openhands-agent-server.md`
- `docs/websocket-runtime.md`
- `docs/workspace-and-lifecycle.md`
- `docs/linear-and-tools.md`
- `docs/operations.md`
- `docs/testing-and-operations.md`

When changing milestones or task sequencing, update `docs/implementation-plan.md`.

When changing the pinned OpenHands assumptions, update `docs/sources.md`.

## File map

- `README.md`: project summary and implementation path
- `docs/architecture.md`: runtime architecture
- `docs/specs/symphony-spec-alignment.md`: upstream spec mapping
- `docs/openhands-agent-server.md`: agent-server integration choices
- `docs/codex-app-server-harness.md`: local Codex app-server stdio harness,
  launch contract, JSON-RPC lifecycle evidence, and benchmark results
- `docs/websocket-runtime.md`: wire contract and recovery behavior
- `docs/workspace-and-lifecycle.md`: workspace ownership and hooks
- `docs/linear-and-tools.md`: Linear integration and GraphQL helper assets
- `docs/memory.md`: project memory capture, LadybugDB indexing, documentation sync,
  and archive guard design
- `docs/code-intelligence.md`: agent and operator workflow for AST-backed code
  intelligence
- `docs/ui-frankentui.md`: operator UI design
- `docs/repository-layout.md`: crate ownership
- `docs/deployment-modes.md`: local MVP and hosted follow-on
- `docs/installer-and-distribution.md`: future signed installer, component
  selection, update, and LadybugDB runtime packaging strategy
- `docs/configuration.md`: target repo bootstrap and runtime config
- `docs/waiting-and-service-tiers.md`: when model-backed runs start, Codex service
  tiers, usage accounting and limits
- `docs/operations.md`: doctor, rehydration, diagnostics, packaging, and local ops
- `docs/testing-and-operations.md`: test strategy and validation layers
- `docs/tasks/`: issue-ready implementation work items

---

## AI PR Review Overlay

This repository uses an automated AI PR review system. The active provider is
recorded under `Automated AI PR review` in `WORKFLOW.md`: the OpenHands PR
Review plugin, Codex code review (see `docs/codex-code-review-setup.md`) or
Claude Code review (see `docs/claude-code-review-setup.md`).

### How it works

- OpenHands provider: the `.github/workflows/ai-pr-review.yml` workflow runs
  on PR events using the OpenHands PR review plugin with repository-specific
  guidance
- Codex provider: the Codex GitHub integration reviews PRs on open and on an
  exact `@codex review` comment, applying the `## Review guidelines` guidance
  in the closest `AGENTS.md`
- Claude provider: `.github/workflows/claude-code-review.yml`, installed in
  target repositories by `init` or `update --code-review claude`, reviews PRs
  on open and on the `review-this` label with a Claude subscription token. Its
  source is `crates/opensymphony-cli/src/claude_code_review.yml`
- Every PR receives one clean full-PR scan for the current head and at most eight
  scans total when automated review is active. Stop on a clean no-issues or 👍
  result for that head. A new head after CI or review remediation needs
  a new scan within the limit. After scan 8, use
  exact-commit local review instead of scan 9.
- Reviews focus on correctness, security, and maintainability
- Automated review never counts as a human approval. Manual landing is the
  default. On opted-in projects the trusted workflow may squash eligible
  same-repository PRs into `develop` after a clean, verified Codex review
  and required checks for the same SHA. Follow the
  [operator guide](docs/review-gated-auto-merge.md) and the readiness procedure
  in `WORKFLOW.md`. Preserve human holds and keep promotion manual.

### Repository-specific review guidance

The `.agents/skills/custom-codereview-guide.md` file contains project-specific rules:

- Async/concurrency safety (locks, cancellation, blocking operations)
- Error handling patterns (explicit enums, context-rich errors)
- Workspace safety (path containment, sanitization)
- WebSocket resilience (reconnect, reconciliation)
- State machine correctness
- Forward compatibility (serde patterns)
- Testing requirements

### Evidence requirements

Substantive PRs should include an `Evidence` section showing:
- Test output for behavior changes
- Benchmarks for performance changes
- Usage examples for new features
- Reproduction case and verification for bug fixes

### Triggering review

With the OpenHands or Claude provider, the AI review runs automatically on:
- PR opened (non-draft, same-repo)
- PR marked ready for review
- `review-this` label added

When remediation changes the head after a non-clean scan, an additional scan
(up to scan 8) is explicit: remove any existing `review-this` label and add it
again. Ordinary pushes do not trigger another scan, and a clean scan is not
re-triggered.

With the Codex provider, the initial review runs automatically on PR open;
request a needed post-remediation scan, up to scan 8, by posting a comment that
is exactly `@codex review`. Do not re-trigger a clean scan.
Never mention
`@codex` with any other text (it starts a cloud task billed to general Codex
usage, outside the orchestration), and never ask Codex to fix or push changes.
