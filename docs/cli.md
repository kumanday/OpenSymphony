---
type: topic-doc
area: cli
visibility: public
last_memory_sync: 2026-12-14T17:32:08.618874+00:00
---

# Cli

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

Use `opensymphony run` to start orchestration and `opensymphony desktop` to launch the cached UI.

**Verification.** Check `opensymphony --help` and the selected subcommand’s help before scripting it.

**Failure mode.** The demo daemon can display a working dashboard without polling any real issues.

[`crates/opensymphony-cli/src/lib.rs`](../crates/opensymphony-cli/src/lib.rs) · [PR #246](https://github.com/kumanday/OpenSymphony/pull/246) · [PR #245](https://github.com/kumanday/OpenSymphony/pull/245) · [PR #240](https://github.com/kumanday/OpenSymphony/pull/240)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
