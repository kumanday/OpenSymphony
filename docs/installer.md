---
type: topic-doc
area: installer
visibility: public
last_memory_sync: 2026-12-14T17:32:08.886067+00:00
---

# Installer

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The CLI checks the bundle manifest and executable digest before launching a desktop build.

**Verification.** Run `opensymphony desktop --dry-run` with a verified bundle and inspect the selected path.

**Failure mode.** An absent release index can accompany a valid cached bundle. A checksum failure still requires investigation.

[`crates/opensymphony-cli/src/desktop_launcher.rs`](../crates/opensymphony-cli/src/desktop_launcher.rs) · [PR #195](https://github.com/kumanday/OpenSymphony/pull/195) · [PR #193](https://github.com/kumanday/OpenSymphony/pull/193) · [PR #192](https://github.com/kumanday/OpenSymphony/pull/192)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
