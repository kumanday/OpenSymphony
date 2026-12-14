---
type: topic-doc
area: build
visibility: public
last_memory_sync: 2026-12-14T17:32:08.617426+00:00
---

# Build

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The published Rust package includes the internal modules through the root crate.

**Verification.** Run `cargo check --locked` and inspect the packaged file list with `cargo package --list`.

**Failure mode.** A module can compile in a checkout while an excluded asset fails in the packaged crate.

[`Cargo.toml`](../Cargo.toml) · [PR #242](https://github.com/kumanday/OpenSymphony/pull/242) · [PR #241](https://github.com/kumanday/OpenSymphony/pull/241) · [PR #236](https://github.com/kumanday/OpenSymphony/pull/236)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
