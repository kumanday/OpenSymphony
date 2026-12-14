---
type: topic-doc
area: release
visibility: public
last_memory_sync: 2026-12-14T17:32:08.991798+00:00
---

# Release

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The root crate and desktop manifests share a release version.

**Verification.** Run `npm run package:release --workspace=@opensymphony/desktop -- --dry-run` and compare the artifact name with the intended tag.

**Failure mode.** A new crate tag alone does not provide a desktop archive for every platform.

[`scripts/package_desktop_release.mjs`](../scripts/package_desktop_release.mjs) · [PR #189](https://github.com/kumanday/OpenSymphony/pull/189)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
## 3.0.0 multi-repository and ACP release boundary

Version 3.0.0 includes explicit `project_set` routing and a production local
ACP v1 worker route. Existing `legacy_single` routing remains available. The
[multi-repository guide](multi-repository.md), [ACP guide](acp.md), and
[3.0 upgrade guide](migration-3.0.0.md) explain selection and recovery for
operators new to these paths.

Before shipping the multi-repository route for a project set, run
`scripts/hermetic_multi_repo_lifecycle.sh` against the selected config at a
clean commit, then run the opt-in disposable live gate. Record the same commit
and selected config SHA-256 in both artifacts, verify exact-head CI, and check
that teardown left no disposable resources. The procedure and bounded rollout
conditions are in [multi-repository rollout](multi-repository-rollout.md).

Before claiming an ACP vendor profile is qualified, check the executable
version and login, then run the authenticated tracked-issue and restoration
tests in [ACP live qualification](acp-live-qualification.md). Profile preflight
alone does not prove authentication or optional protocol support. The pinned
Cursor and Devin runs qualified `session/load`; neither advertised
`session/resume` in that run.

Keep the root crate, desktop package, Tauri metadata, and both Cargo lockfiles
at `3.0.0`. The root `package-lock.json` must record the desktop package at
the same version. Run the default bundled-mode Clippy and tests, frontend
build, and the desktop parity guard before tagging or publishing:

```bash
npm run package:release --workspace=@opensymphony/desktop -- --dry-run
```

The dry run checks desktop version parity without writing release assets.

## 2.11 Rust toolchain boundary

OpenSymphony 2.11.0 requires Rust 1.97.1 for the root CLI and desktop crate and
uses Cargo Resolver 3. The repository toolchain, package `rust-version`, Clippy
MSRV, CI toolchain, and desktop metadata must remain aligned.

Users upgrading from a CLI older than 2.11 may need to bypass an older
checkout-local toolchain override:

```bash
rustup update stable
cargo +stable install opensymphony --locked
```

## M12.9 Code Graph desktop release gate

The Code Graph follow-on is release-ready only when the web and packaged
desktop shells use the production HTTP/native adapters and the empty-database
index action is present in the installed bundle. Before publishing, verify
that the root crate and desktop metadata remain in lock-step across
`Cargo.toml`, `apps/desktop/package.json`, `apps/desktop/src-tauri/Cargo.toml`,
`apps/desktop/src-tauri/Cargo.lock`, `apps/desktop/src-tauri/tauri.conf.json`,
and the root `package-lock.json`.

Use the default bundled-mode checks plus the package parity guard:

```bash
cargo clippy --all-targets -- -D warnings
cargo test
npm run build --workspace=@opensymphony/desktop
npm run package:release --workspace=@opensymphony/desktop -- --dry-run
```

The dry run must pass without creating a release archive. The desktop smoke
must launch the packaged bundle against a real gateway and verify repository
indexing, progress/error/retry rendering, completion refresh, and target
revision provenance; fixture mode is only a visualization-workbench check.
