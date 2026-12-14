---
type: topic-doc
area: rust
visibility: public
last_memory_sync: 2026-12-14T17:32:09.000551+00:00
---

# Rust

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The root crate and CI use a pinned Rust compiler with rustfmt and Clippy.

**Verification.** Run `cargo fmt --all --check` and `cargo clippy --locked --all-targets -- -D warnings` before publishing changes.

**Failure mode.** A local toolchain override can mask a failure on the pinned compiler.

[`rust-toolchain.toml`](../rust-toolchain.toml)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
