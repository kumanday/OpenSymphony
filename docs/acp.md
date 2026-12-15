---
type: topic-doc
area: acp
visibility: public
last_memory_sync: 2026-12-14T17:32:08.595371+00:00
---

# ACP harness

ACP is a way to run an agent that speaks Agent Client Protocol v1 over a local
stdio process. OpenSymphony still owns issue scheduling, workspaces, retries,
and operator decisions. The agent process works inside the issue's checkout.
ACP is an execution choice: it can run a single-repository issue or a child in
a [multi-repository project](multi-repository.md).

```mermaid
sequenceDiagram
    participant S as OpenSymphony scheduler
    participant H as ACP session host
    participant A as Local ACP agent
    participant O as Operator client
    S->>H: Start turn in the issue checkout
    H->>A: initialize, session/new, session/prompt
    A-->>H: Updates and optional permission request
    H-->>S: Bound run events and pending request
    S-->>O: Run detail and request options
    O->>S: Answer for the current run
    S->>H: Deliver bound answer
    H->>A: ACP callback response
    A-->>H: Prompt result
    H-->>S: Outcome and retained session state
```

## Configure a local agent

[Worker memory setup](worker-memory.md#acp-profiles) covers HTTP attachments
and the explicit CLI option for adapters such as pi-acp.

Install the agent's CLI and complete its own login first. Then add a named
profile to the selected central config. This excerpt assumes the rest of the
instance and tracker configuration already exists:

```yaml
routing:
  harness: acp
  harness_profile: cursor
acp:
  profiles:
    cursor:
      command: /absolute/path/to/agent
      args: [acp]
      transport: stdio
      protocol_versions: [1]
      permissions:
        mode: operator
```

`routing.harness_profile` chooses a profile ID; the ID is not a vendor switch
in the scheduler. Use an absolute executable path and literal arguments. If
the agent needs environment credentials, map target names to source variable
names under `env_refs`; do not put values in the file or arguments. Omit
`auth` when the CLI's existing login is sufficient. An explicit `auth.method_id`
must be advertised by the agent.

For Claude Code and Antigravity, these profile entries go under
`acp.profiles`. Select one name in `routing.harness_profile` and set
`routing.harness` to `acp`. Replace the executable paths with local ones.

```yaml
claude:
  command: /absolute/path/to/claude-agent-acp
  args: []
  permissions: { mode: operator }
antigravity:
  command: /absolute/path/to/agy
  args: [acp]
  permissions: { mode: operator }
```

The [Claude Agent ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp)
can use an installed Claude Code CLI via `CLAUDE_CODE_EXECUTABLE`.
Antigravity exposes its own [ACP server](https://antigravity.google/docs/cli/acp/).
The [desktop activity check](acp-live-qualification.md#desktop-activity-check)
describes the versions and operations tested.

With `permissions.mode: operator`, a live TUI, web, or desktop client must be
available to answer permission requests. `deny` selects an offered one-time
rejection; `allow_once` selects an offered one-time approval for a trusted
unattended profile. Unsupported options are cancelled rather than guessed.
See [ACP profile configuration](configuration.md#acp-stdio-profiles) for session
model/mode/options, host services, MCP attachments, deadlines, and extension
registration.

Run `opensymphony run --config <path>` after selecting the profile. A profile
preflight checks the executable and configuration; the live session negotiates
authentication, persistence, modes, options, and optional methods. Inspect
`/api/v1/capabilities` and the active run detail before offering an operation
to an operator. A profile entry alone does not mean that an optional method is
available.

## Sessions, recovery, and vendor support

The session host retains an idle agent process for compatible later turns.
Recovery loads or resumes a known session only when the peer advertised the
method. If a prompt might have been submitted before a disconnect, the run is
fenced for reconciliation; OpenSymphony does not resend that prompt blindly.
Cancel acknowledgement follows a matching stopped prompt result. The
[operations guide](operations.md#acp-client-validation-and-limits) describes
limits and recovery diagnostics.

The [live qualification report](acp-live-qualification.md) records tracked
issue runs through pinned Cursor and Devin CLIs. Both advertised
`session/load`; neither advertised `session/resume` in that qualification.
Cursor's registered plan and todo methods are limited to its observed pinned
version. Generic ACP v1 profiles do not inherit those vendor methods.

ACP agents are local processes with trusted host access. Choose the executable,
credentials, and permission policy accordingly. The process runs with its
current directory set to the issue workspace.

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

An ACP session belongs to its selected profile and issue workspace. The host retains that session across prompts.

**Verification.** Compare the negotiated capabilities and working directory with the selected profile before submitting a prompt.

**Failure mode.** After a disconnect, reconcile the last submission before retrying. A second prompt can repeat work.

[`crates/opensymphony-acp/src/host.rs`](../crates/opensymphony-acp/src/host.rs) · [PR #247](https://github.com/kumanday/OpenSymphony/pull/247) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
