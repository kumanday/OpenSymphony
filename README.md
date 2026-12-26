# OpenSymphony

[![Ask DeepWiki](docs/images/deepwiki.svg)](https://deepwiki.com/kumanday/OpenSymphony)

OpenSymphony runs coding agents on [Linear](https://linear.app) issues. It
implements [OpenAI Symphony](https://github.com/openai/symphony/blob/main/SPEC.md)
in Rust. The scheduler checks dependencies, prepares a Git checkout for each
eligible issue, and dispatches OpenHands, Codex, or a local ACP agent. The
desktop app shows what each agent is doing and what blocks the next task.

[Quick start](#quick-start) · [Desktop](#desktop) · [Project memory](#project-memory) · [Documentation](#documentation) · [Website](https://opensymphony.dev/) · [Changelog](https://opensymphony.dev/changelog/)

![Task Graph with the dependencies of VIZ-117 highlighted across the Current and Backlog columns](docs/images/os-tg-ancestry-critical-path.png)

In the [sample project](docs/graph-view.md#graph-visualization-workbench)
shown here, the release evidence pack (VIZ-117) is waiting on two tasks.
Select it in the Task Graph to trace both paths back to their blockers.

## Quick start

> **Upgrading from v3?** Back up your instance and keep the v3 executable.
> Follow the [graph upgrade guide](docs/graph-upgrade.md) on a private copy
> before running v4 against an existing catalog. Migrate the graph and
> [update the workflow instructions](#updating-an-installation) separately.

### Prerequisites

Start with Git, Rust 1.97.1 or newer, a repository you can clone, and a
Linear project. See [platform setup](docs/prerequisites.md) for installation
instructions. Use a trusted machine and repository. Agents and workflow
hooks can run commands and access files on the host.

### Installation

Install the [OpenSymphony CLI](https://crates.io/crates/opensymphony) from crates.io.

```bash
cargo install opensymphony --locked
```

If the checkout pins an older Rust toolchain, use `rustup update stable`
and `cargo +stable install opensymphony --locked`.

### Bootstrap a target repo

From the repository you want agents to work on, run the setup wizard.

```bash
cd /path/to/target-repo
opensymphony init
```

Enter the project slug from the Linear project URL, choose the target
branch for pull requests (default `develop`), and select a review provider.
If you skip the slug during setup, fill in `tracker.project_slug` in
`WORKFLOW.md` before starting the scheduler.

For a noninteractive setup targeting `main` with automated review disabled,
replace `example-123abc` with your project's `slugId`.

```bash
opensymphony init --non-interactive \
  --linear-project-slug example-123abc \
  --target-branch main \
  --review-provider none
```

`init` fetches the [project template](https://github.com/kumanday/OpenSymphony-template).
Check the Linear project, clone URL, and hooks in `WORKFLOW.md`. Review
`config.yaml`, the shared skills in `.agents/skills/`, and the memory policy
in `.opensymphony/memory/memory.yaml`. If you already have `AGENTS.md`, the
wizard saves its suggestions in `AGENTS-example.md`. If you select the
[OpenHands PR review plugin](https://github.com/OpenHands/extensions/tree/main/plugins/pr-review),
the wizard can also configure GitHub Actions through `gh`. To review PRs with a
Claude subscription, select `claude` and follow the
[Claude Code review setup](docs/claude-code-review-setup.md). Commit and push
the reviewed files so new issue checkouts receive them.

### Common environment

Create a [Linear API key](https://linear.app/settings/account/security) and
set it in the shell that will run OpenSymphony. Keep credentials out of Git.

```bash
export LINEAR_API_KEY="<your-linear-api-key>"
```

Choose [OpenHands](#openhands-runtime-environment),
[Codex](#codex-runtime-environment), or [an ACP agent](#acp-agents) for
your first run. The [configuration guide](docs/configuration.md) covers
model profiles, credentials, and routing overrides.
[Connect workers to project memory](docs/worker-memory.md) for Codex,
OpenHands, Pi, Claude Code, OpenCode and DeepSeek Harness. The guide covers
MCP setup, Codex shell allowlists and a live read check.

### OpenHands runtime environment

OpenHands is the default. Install `uv` and Python 3.13.12, then provision the
managed agent-server. For an OpenAI-compatible provider, use its model ID,
API key, and base URL. This example uses the Fireworks endpoint.

```bash
opensymphony install openhands
export OH_SECRET_KEY="<stable-random-secret>"
export LLM_MODEL="openai/accounts/fireworks/models/glm-5p1"
export LLM_API_KEY="<your-provider-api-key>"
export LLM_BASE_URL="https://api.fireworks.ai/inference/v1"
```

Keep the same `OH_SECRET_KEY` across restarts so OpenHands can decrypt
stored secrets. See [OpenHands agent-server](docs/openhands-agent-server.md)
for the managed runtime and streaming options.

### Codex runtime environment

Install the [Codex CLI](https://developers.openai.com/codex/cli) and sign
in with your account. Use `codex login --device-auth` for device login.

```bash
codex login
export OPENSYMPHONY_HARNESS=codex_app_server
```

OpenSymphony uses the local Codex login and configured default model. Set
`OPENSYMPHONY_MODEL` to override the model or `OPENSYMPHONY_CODEX_BIN` to
select a binary outside `PATH`. Codex-only runs skip the OpenHands install,
server, and provider credentials. The [Codex app-server](docs/codex-app-server-harness.md)
runs with full host access and approval prompts disabled.

### ACP agents

To use Claude Code or Google Antigravity, install and authenticate the agent,
then add its [ACP profile](docs/acp.md#configure-a-local-agent) under
`acp.profiles` in `config.yaml`. Set `routing.harness` to `acp` and
`routing.harness_profile` to the profile name. Keep an operator client
connected for profiles that ask you to approve tool use.

### Running the orchestrator

From the initialized repository, check the configuration and start the scheduler.

```bash
opensymphony doctor
opensymphony run
```

Use `opensymphony run --config /absolute/path/to/config.yaml` for a central
configuration. The default control plane listens on `127.0.0.1:2468`. If
you run another instance, give it a different `control_plane.bind` address.
Stop the scheduler with Ctrl-C so it can shut down managed processes.

In a [multi-repository project](docs/multi-repository.md), repository labels
route child issues to their checkouts. The parent waits for its children
and checks the combined result. Choose the agent independently of the
repository.

## Desktop

With the scheduler running, open a second terminal in the target repository
and launch the desktop app.

```bash
opensymphony desktop
```

`opensymphony app` launches the same client. For terminal monitoring, run
`opensymphony tui`.

Select a running task and open **Inspector → Activity**. Messages grow in
place as text arrives. Expand a command to read its output, scroll up to
inspect earlier steps, and choose **Jump to latest** to follow the run again.
The [Activity pane](docs/desktop.md#following-a-run) shows up to 50 recent
events. Streaming detail depends on the agent and provider.

![Activity showing an agent editing the graph renderer, 12 passing tests, and a desktop build in progress](docs/images/desktop-activity.png)

<details>
<summary>Desktop installation and updates</summary>

The launcher verifies bundles under `~/.opensymphony/desktop/<version>/`.
On first launch it looks for a compatible archive in the CLI's GitHub
release. If a download is unavailable, it checks the prerequisites for a
local source build, including Node.js, npm, and Tauri dependencies.

A cached installation checks for updates before launch. If the default
release index returns 404, the verified bundle starts quietly. Use
`opensymphony desktop --no-update` to skip the check, `--dry-run` to inspect
the cache, or `--bundle-dir <path>` to supply a local bundle. See the
[desktop guide](docs/desktop.md) and [installer specification](docs/specs/desktop-app-installer-auto-update-spec.md)
for mirrors, install paths, and checksum verification.

</details>

## Project memory

Workers read shared memory through the [scoped MCP server](docs/worker-memory.md).
The orchestrator supplies the connection when it starts a worker.

When an issue reaches a terminal state, OpenSymphony can capture its Linear
history, linked GitHub pull requests, and changed files. It stores the
relationships in LadybugDB, writes a private Markdown file for each issue,
and syncs stable topics to public documentation. The generated configuration
enables capture and leaves automatic archival off.

The Knowledge Graph groups related work by area. Select a record to inspect
its sources and follow links to other decisions.

![Knowledge Graph grouping sample records into seven areas, including Memory Graph, Gateway, and Desktop Shell](docs/images/os-kg-atlas.png)

<details>
<summary>Inspect a memory capsule and explore the Code Graph</summary>

Open an issue capsule to read its summary and follow its connections. You
can also open `.opensymphony/memory/` as an Obsidian vault. Keep the graph
and capsules private. The shared `memory.yaml` policy belongs in Git.

![Inspector showing four connections for the selected Bundle Import Export Round-Trips record](docs/images/os-kg-memory-capsule.png)

The [Code Graph](docs/graph-view.md#code-graph-surface) maps directories,
files, and symbols in an indexed revision. Use it to navigate from a changed
path to a declaration and inspect its source.

![Code Graph showing the sample repository grouped by directory with a symbol detail panel](docs/images/desktop-code-graph.png)

</details>

### Inspect and refresh memory

Run `opensymphony memory status` to inspect the store. Use
`opensymphony memory brief APP-42` for one issue or
`opensymphony memory related --area openhands-runtime` for a topic.
Use `opensymphony memory capture APP-42` to add a missing issue.

Before maintenance, stop the memory service and back up the instance.
Recapture checks existing records against the Git history of the repository
that owns them. Run these previews from that checkout.

```bash
# Which Markdown capsules need rebuilding from the graph?
opensymphony memory regenerate-capsules --all --dry-run

# Which recorded merges can Git verify, including archived issues?
opensymphony memory recapture --all --include-archived --dry-run

# What can Linear attachments and GitHub add for one issue?
opensymphony memory recapture --issue APP-42 --include-archived \
  --linear --github --dry-run

# What would change in the public topic documents?
opensymphony memory sync-docs --dry-run
```

`--linear` checks active and archived attachments. Both `--linear` and
`--github` contact their providers during previews. Investigate `gaps` and
follow the [review procedure](docs/graph-upgrade.md#review-recapture-exceptions)
to record verified exceptions. The report lists those separately under
`reviewed_exceptions`.

After reviewing a preview, drop `--dry-run` to apply that operation.
`opensymphony memory sync-docs` rebuilds all eligible topics. Use
`--since-last-sync` for pending captures only. Run
`opensymphony memory lint --public-docs` and review `git diff -- docs`
before publishing. See [project memory](docs/memory.md) for capture policy,
imports, and archive checks.

## Updating an installation

Run `opensymphony update` in an initialized repository to check for a newer
CLI, refresh template-managed skills, and repair the local memory setup.
Save any custom skill edits first. The regular update preserves `WORKFLOW.md`
and `AGENTS.md`.

Use these commands separately to change workflow settings in place.

```bash
# Preview the v4 instructions, then apply them to this checkout.
opensymphony update --memory-directives --dry-run
opensymphony update --memory-directives
git diff -- WORKFLOW.md
```

To target `main` and use Codex review in an existing project, run the following.

```bash
opensymphony update --target-branch main --code-review codex
```

`--code-review` accepts `openhands`, `codex`, `claude`, or `none`. The CLI uses
`gh` to enable the selected provider's existing review workflow and disable the
others. For `claude`, it also installs the workflow if it is missing. See [configuration](docs/configuration.md)
for review setup and permissions.

Projects using Codex or Claude review can opt into [automatic squash merges to
`develop`](docs/review-gated-auto-merge.md). Manual approval is the default.
The [setup example](docs/review-gated-auto-merge.md#worked-example-for-a-project-with-one-ci-job)
covers CI job selection, GitHub rules, a maintainer bypass and activation.

## Architecture

The Rust scheduler owns dispatch, concurrency limits, retries, and recovery.
It reads Linear directly. Agents use the repository's [GraphQL helpers](docs/linear-and-tools.md)
to update issues. Operator clients read snapshots and events from the control
plane.

```mermaid
flowchart TB
    linear["Linear"] -->|Issue state| scheduler["Rust scheduler"]
    config["WORKFLOW.md and config.yaml"] --> scheduler
    scheduler --> workspace["Issue workspace"]
    scheduler --> harness["Selected runtime"]
    harness --> oh["OpenHands agent-server"]
    harness --> codex["Codex app-server"]
    harness --> acp["ACP agent"]
    oh --> workspace
    codex --> workspace
    acp --> workspace
    scheduler --> control["Control plane"]
    control --> operator["Desktop, web, and terminal clients"]
    scheduler -->|Completed work| memory["LadybugDB and Markdown"]
```

### Internal boundaries

OpenSymphony ships as one Rust crate. The [module map](src/lib.rs) and
[repository layout](docs/repository-layout.md) show how the subsystems fit
together. OpenHands uses REST for operations and a [WebSocket stream](docs/websocket-runtime.md)
with event reconciliation. Codex and ACP communicate over local stdio.

## Deployment modes

The default deployment runs on a trusted host. OpenHands runs share one
managed local agent-server. Codex and ACP use their own local executables.
See [deployment modes](docs/deployment-modes.md) and [operations](docs/operations.md)
for transport settings and diagnostics.

## Workspace lifecycle

Each issue gets a stable, sanitized directory under the workspace root.
The generated `after_create` hook clones the repository. `before_run` and
`after_run` run around each attempt. `before_remove` runs before cleanup.
See [workspace lifecycle](docs/workspace-and-lifecycle.md) for reuse,
timeouts, and recovery.

## Debugging sessions

Run `opensymphony debug APP-42` from the target repository to resume a
supported conversation in its original workspace. For a Codex issue,
`opensymphony debug --app APP-42` prints the app link. The session registry
lives in `.opensymphony/conversation.json` inside the issue workspace.

For managed OpenHands sessions, leave the orchestrator running so the
debugger can reuse its server. See [operations](docs/operations.md) for
archived conversations, startup diagnostics, and rehydration.

## Testing

From an OpenSymphony source checkout, run the Rust checks and frontend tests.

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
npm ci --include=dev
npm run build --workspace=@opensymphony/gateway-schema
npm run type-check
npm test -- --runInBand
```

See [testing and operations](docs/testing-and-operations.md) for live
OpenHands tests and end-to-end checks.

## Documentation

| Task | Guides |
| --- | --- |
| Configure a project | [Configuration](docs/configuration.md) · [Multiple repositories](docs/multi-repository.md) · [Linear](docs/linear-and-tools.md) |
| Choose an agent | [OpenHands](docs/openhands-agent-server.md) · [Codex](docs/codex-app-server-harness.md) · [ACP](docs/acp.md) |
| Follow a run | [Desktop](docs/desktop.md) · [Graph views](docs/graph-view.md) · [Operations](docs/operations.md) |
| Maintain project knowledge | [Memory](docs/memory.md) · [Code intelligence](docs/code-intelligence.md) · [Graph migration and recapture](docs/graph-upgrade.md) |
| Upgrade an older installation | [Linear migration](docs/migration-1.0.0.md) · [Repository and agent routing](docs/migration-3.0.0.md) |
| Contribute | [Architecture](docs/architecture.md) · [Development](docs/DEVELOPMENT.md) · [Agent guidelines](AGENTS.md) · [Distribution](docs/installer-and-distribution.md) |

## Safety and security

Separate checkouts keep working trees independent. They share the host's
filesystem and process permissions. Local Codex runs use full access with
approval prompts disabled. Review hooks and agent settings before dispatch,
use trusted repositories, and keep the control plane on loopback. See
[local safety](docs/operations.md#8-local-safety).

## Version pinning

The [Rust toolchain](rust-toolchain.toml) pins Rust 1.97.1. The
[managed OpenHands environment](tools/openhands-server/pyproject.toml)
uses Python 3.13.12 and pins the agent-server and SDK to 1.24.0. Source
builds use [LadybugDB 0.23.1](.cargo/config.toml) with matching native bindings.

## License

[MIT](LICENSE)

## Acknowledgments

- [OpenAI Symphony](https://github.com/openai/symphony) defines the orchestration specification.
- [OpenHands](https://github.com/OpenHands/OpenHands) provides the managed agent-server.
- [Codex app-server](https://github.com/openai/codex/tree/main/codex-rs/app-server) provides local Codex sessions.
- [Agent Client Protocol](https://agentclientprotocol.com/) defines the interface for ACP agents.
