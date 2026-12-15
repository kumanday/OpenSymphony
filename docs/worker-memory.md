# Connect a worker to project memory

An issue checkout contains the code the worker can edit. The orchestrator
owns the project memory database and issues a scoped read grant. The worker
can use native MCP tools or run `opensymphony memory` as an MCP client.
Both use the same supervised server and access checks.

## Set up the project

1. Run `opensymphony init` in the target repository. It initializes the memory
   policy. For an existing project missing only that policy, run
   `opensymphony memory init` from the owning checkout.
2. Choose a harness in [configuration](configuration.md). With memory initialized,
   `opensymphony run` starts the loopback server by default. To make this
   explicit, set `serve: true` in the existing `memory` section of `config.yaml`.
   Capture and archival are separate settings.
3. Start the orchestrator. Check the startup log for the memory server and
   verify a read **inside a dispatched issue** as described below. A successful
   lookup in your login shell tests a different environment.

Keep the worker CLI on the same OpenSymphony release as the orchestrator.
The runtime supplies the endpoint, bearer and scope at launch. Never save a
worker token in a profile, project file, prompt or issue. Do not start another
memory server in an issue checkout.

## Choose the connection

| Harness | How the worker connects |
| --- | --- |
| Codex app-server | OpenSymphony configures a required native `opensymphony-memory` server for the process. Use the shell setup below if workers also run CLI commands. |
| Managed OpenHands | The orchestrator supplies [MCP configuration](https://docs.openhands.dev/sdk/guides/mcp) and the worker grant on the individual conversation. Prefer the native tools. Keep grants out of the shared agent-server environment. |
| Claude Code via [Claude Agent ACP](https://github.com/agentclientprotocol/claude-agent-acp) | Use the default HTTP attachment if the adapter advertises HTTP and managed policy allows client servers. Verify the server in the session. |
| [OpenCode ACP](https://opencode.ai/docs/acp/) | Start `opencode acp` with the HTTP profile below. OpenCode 1.18.21 advertised HTTP during the local initialization check. |
| Pi via [pi-acp](https://github.com/svkozak/pi-acp#limitations) | Use `memory_transport: cli` for pi-acp 0.0.36. It advertised no HTTP support and does not forward session servers to Pi. |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/acp/acp/README.md) | Use the ACP profile of the installed harness. Check its advertised transports. Select CLI mode if the adapter cannot attach HTTP and provides a local shell. |

These are connection choices. Verify each installed version and policy with
the read test. A successful ACP handshake alone cannot establish tool access.

### Codex shell commands

OpenSymphony passes the server URL and the **name** of the bearer variable
using a per-process [Codex MCP override](https://developers.openai.com/codex/mcp/).
The app-server reads the grant independently of the environment it gives
shell commands. No permanent server entry is needed.

If you already restrict shell variables with `shell_environment_policy.include_only`,
you can extend that list during onboarding.

```bash
opensymphony init --configure-codex-memory
```

This runs normal project initialization and also updates the existing nonempty
list in `$CODEX_HOME/config.toml` (default `~/.codex/config.toml`). The option
is explicit because the file applies to other Codex sessions. It preserves
existing entries, comments, inheritance and exclusions. It leaves absent or
empty lists alone. For an initialized project, you can instead add the following
names to your existing list.

```toml
# Entries inside the existing include_only array
"OPENSYMPHONY_MEMORY_ENDPOINT",
"OPENSYMPHONY_MEMORY_TOKEN",
"OPENSYMPHONY_MEMORY_PROJECT",
"OPENSYMPHONY_MEMORY_PROJECT_SET",
"OPENSYMPHONY_MEMORY_EXECUTION_REPO",
"OPENSYMPHONY_MEMORY_AUTHORIZED_REPOSITORIES",
"OPENSYMPHONY_MEMORY_RUN_ID",
"OPENSYMPHONY_MEMORY_ATTEMPT",
```

Check [Codex shell policy](https://developers.openai.com/codex/config-reference/)
for filters that remove tokens before the allowlist runs. If the policy
excludes the token, use native MCP. Keep default secret filtering in place.
Avoid a wildcard that includes `OPENSYMPHONY_MEMORY_ADMIN_TOKEN`. Start a new
app-server process after editing the policy.

### ACP profiles

Merge the relevant profile into your [ACP configuration](acp.md). Replace
the paths with your installed executables and set `harness_profile` to the
chosen entry. The process transport remains ACP over stdio in both modes.

```yaml
routing:
  harness: acp
  harness_profile: pi
acp:
  profiles:
    pi:
      command: /absolute/path/to/pi-acp
      memory_transport: cli
    claude:
      command: /absolute/path/to/claude-agent-acp
    opencode:
      command: /absolute/path/to/opencode
      args: [acp]
    deepseek:
      command: /absolute/path/to/dsh
      args: [--profile, acp]
```

- **http** is the default. Check `agentCapabilities.mcpCapabilities.http` in
  [ACP initialization](https://agentclientprotocol.com/protocol/initialization).
  The host sends the URL and Authorization header in `mcpServers` during
  [session setup](https://agentclientprotocol.com/protocol/session-setup).
  A missing required transport fails setup before the prompt.
- **cli** explicitly omits the native attachment. The agent must be able to run
  `opensymphony` on PATH in its issue workspace and retain the injected worker
  variables. The CLI sends JSON-RPC over HTTP to the same MCP endpoint. Keep
  the agent's terminal policy and command approvals in effect. An agent that
  can neither attach HTTP nor run the CLI cannot use scoped memory.

Use the launcher for your installed DeepSeek version. The upstream source
checkout uses `pnpm dsh --profile acp`. Configure an absolute launcher that
preserves the issue working directory and reserves stdout for ACP.

The runtime owns the memory variables. Leave them out of `env_refs`.
Use a local harness that can reach the orchestrator's loopback address.
A remote machine or isolated container has its own loopback interface.

## Verify a worker read

Use the active issue identifier and a known predecessor in the same project.
In a native client, select `memory.context` on `opensymphony-memory` and pass
the issue and the project and repository scope supplied in the worker prompt.
For a shell client, check presence without printing credentials.

```sh
test -n "$OPENSYMPHONY_MEMORY_ENDPOINT" && test -n "$OPENSYMPHONY_MEMORY_TOKEN" &&
  opensymphony memory context --issue APP-42 --include APP-41
```

Check for the expected predecessor evidence. For a code lookup, add
`--paths src/lib.rs --include-code-intel` with a path that exists in the
execution repository. The server resolves the granted repository identity.
A parent with several repositories must specify an authorized repository
for code lookups. A sibling's stored snapshot does not grant live checkout access.

| Symptom | What to check |
| --- | --- |
| Missing scoped MCP settings | Check the environment in the actual worker shell. Check that memory is enabled, then start a fresh worker after changing filters. |
| Unsupported required MCP transport | Verify the adapter version or select CLI mode explicitly for a shell-capable adapter. |
| HTTP 401 or 403 | Check the current grant and requested scope. Let the orchestrator renew the session. Never substitute an operator token. |
| Path outside repository root | Check the worker CLI version and whether the shell dropped the grant. Use repository-relative source paths. Keep repository containment checks enabled. |

The CLI recognizes worker scope variables and checks for an ancestor
`.opensymphony/run.json` even when a shell strips the environment. Missing
credentials, rejected requests and transport errors stop the memory command.
With `memory.serve: false`, workers have no project memory service. Maintenance, Linear
archival and offline reads belong in the owning checkout. The local `memory lint --pr-body`
check only validates stdin and does not contact the server or open a catalog.
