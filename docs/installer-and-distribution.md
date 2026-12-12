# Installer and Distribution Strategy

This document tracks the current Cargo install plus lazy desktop launcher path
and the future managed installer/update shape.

## Audience and outcome

Reader: an OpenSymphony implementation agent or maintainer planning packaging,
desktop, web, hosted, or memory-server distribution work.

After reading this document, the reader should be able to decide whether a
change belongs in the current Cargo install path, the developer build
acceleration path, or a future managed installer/update path.

## Current decision

The root CLI statically links LadybugDB. The workspace selects native release
`0.23.1` to match its Rust bindings. Keep the library, headers and dependency
lockfile together for repeatable builds. The [upgrade guide](graph-upgrade.md)
covers the separate offline extraction tool and the cutover procedure.

The CLI also exposes `opensymphony app`, with visible alias
`opensymphony desktop`, as a lazy desktop launcher. It verifies a cached desktop
bundle under `~/.opensymphony/desktop/<version>/` and can materialize an early
local bundle from `--bundle-dir` or `OPENSYMPHONY_DESKTOP_BUNDLE_DIR`. When no
installed or local bundle verifies, it falls back to a best-effort source build:
it checks Rust/Cargo, Node/npm, source archive extraction, and platform
desktop/Tauri prerequisites, attempts known safe Linux package-manager
installation commands when available, prints exact manual commands otherwise,
builds into staging, writes the installed manifest, and promotes only after the
same verification path succeeds. `--dry-run` does not install prerequisites,
download sources, or build; it only verifies an existing cached/local bundle or
reports that a normal run would need source build fallback. A production-signed
native installer and hosted desktop update channels remain future installer
work; the current prebuilt path is the release index plus verified tarball.

Maintainers can produce the current early desktop release assets from a source
checkout with the desktop workspace script:

```bash
npm run build --workspace=@opensymphony/desktop
npm run package:release --workspace=@opensymphony/desktop
```

The package command builds the Tauri desktop binary for the current platform,
then writes these files under `dist/desktop-release/`:

- `opensymphony-desktop-v<VERSION>-<PLATFORM>-<ARCH>.tar.gz`
- `opensymphony-desktop-release-index.json`

`VERSION` is the root Cargo workspace package version. The package command
fails before writing release metadata if `apps/desktop/package.json`,
`apps/desktop/src-tauri/Cargo.toml`, or `apps/desktop/src-tauri/tauri.conf.json`
declare a different desktop version. `PLATFORM`/`ARCH` use the same strings the
CLI verifies (`macos`, `linux`, `windows`, `aarch64`, `x86_64`, and so on). The
desktop Cargo build runs with `--locked`, so lockfile drift fails packaging
instead of producing a release from an uncommitted dependency graph. The same
locked metadata preflight runs when `--skip-build` is used with an existing
binary. The archive contains:

- `opensymphony-desktop-manifest.json`, with version, platform, architecture,
  relative executable path, and executable SHA-256.
- the launch target named by that manifest.

The release index is the metadata asset consumed by the CLI download path. It
uses schema version `1`, lists compatible assets by version/platform/arch, and
records the archive URL, archive SHA-256, and launch target. By default,
cache-miss installs read the versioned GitHub release for the running CLI
version, while update checks read the latest GitHub release index so existing
desktop installs can discover newer compatible bundles. Set
`OPENSYMPHONY_DESKTOP_RELEASE_INDEX_URL` for a mirror or fake release server;
the override applies to both install and update checks.
When an existing release index is present in the output directory, the package
command preserves other assets and unknown top-level metadata, then replaces
only the matching version/platform/arch entry. Upload the archive asset first,
then upload or replace `opensymphony-desktop-release-index.json` last. The
packaging script follows the same rule locally: it stages all output, publishes
the archive, and only then publishes the index, so a failed packaging run does
not leave new metadata claiming an unavailable archive.

Release checklist for desktop bundle metadata:

- Confirm package, Tauri crate, and Tauri config versions match the root Cargo
  version before publishing metadata.
- Upload the `opensymphony-desktop-v<VERSION>-<PLATFORM>-<ARCH>.tar.gz`
  archive first.
- Upload or replace `opensymphony-desktop-release-index.json` last, after the
  archive URL is reachable.
- Preserve existing release-index entries for other platforms and architectures
  unless intentionally replacing them.

The desktop bundle contract is intentionally small and lives in
[Desktop App Installer And Auto-Update Spec](specs/desktop-app-installer-auto-update-spec.md).
The release index selects assets by OpenSymphony version, platform,
architecture, URL, SHA-256 checksum metadata, and launch target. The install
root defaults to `~/.opensymphony/desktop`, while `--install-path <dir>` and
`OPENSYMPHONY_DESKTOP_INSTALL_PATH` choose a custom root with versioned bundles
beneath it. Interactive update prompts default to yes; non-TTY runs do not
prompt and update by default unless `--no-update` is supplied.

## Why a managed installer exists

The installer verifies platform artifacts, installs optional components and
coordinates updates with offline graph backups. Distribution tests must
exercise the packaged executable on clean hosts.

## Future product shape

The future installer should be a signed, platform-native installer or installer
bootstrapper for macOS, Windows, and Linux. It may start as a script for early
testing, but the target experience should be a signed app or package.

The installer should let the user select components:

| Component | Purpose | Native dependencies |
|---|---|---|
| Desktop client | Tauri shell and shared frontend for local or hosted profiles | Desktop webview/runtime requirements |
| Web app server | Gateway-served browser client or local static web server | None beyond the OpenSymphony host if bundled there |
| Orchestrator host | `opensymphony run`, gateway, workspace manager, OpenHands supervisor | Rust executable, OpenHands tooling, optional managed Python/uv |
| Memory server | Local memory MCP server and LadybugDB-backed index | LadybugDB native runtime |
| OpenHands tooling | Pinned local agent-server bundle | Python/uv and pinned OpenHands server assets |

The desktop and web clients must remain clients. They can start or connect to a
local host profile, and they can connect to hosted mode, but they must not
become the authority for scheduling state.

## Component boundaries

The installer should preserve the same boundaries used by the runtime
architecture:

- `opensymphony run` remains the local execution-plane entrypoint.
- GUI launcher behavior belongs to a separate desktop/web command or app flow.
- The desktop client may supervise a local host, attach to an existing local
  host, or connect to hosted mode through profiles.
- The web client connects to a configured gateway URL.
- The memory server is part of the host/runtime component, not the UI-only
  components.
- LadybugDB is a memory-server dependency and should be absent from UI-only
  installs unless the selected profile also installs a local host.

## Native graph distribution requirements

Verify the platform archive digest, OpenSSL linkage, cold start and memory
commands on a clean host for each supported architecture. Retain a versioned
backup for a restore rehearsal. Ship the offline extractor separately.

## Update strategy

The current `opensymphony update` command refreshes the CLI through Cargo and
then updates template-managed agent assets in target repositories. That remains
appropriate for the bundled default.

A future managed update path should be staged:

1. Ship a safe version that still installs through the bundled default but adds
   managed-installer awareness to `opensymphony update`.
2. Teach `opensymphony update` to detect whether the current install is
   Cargo-managed, installer-managed, Homebrew-managed, or otherwise externally
   managed.
3. For installer-managed installs, update the selected components and their
   native dependencies together.
4. For Cargo-managed installations, keep the native release pinned to the Rust
   binding and verify the newly installed binary before switching instances.

This staging matters because existing users run the updater from the version
they already have. They cannot rely on new updater behavior until they first
receive a version that installs and launches safely.

## Relation to the roadmap

This work is complementary to, not a replacement for, current roadmap stories:

- M9.5 developer build acceleration keeps source checkouts fast without
  changing normal user installation behavior.
- M10 web client and external gateway work defines the browser and remote
  gateway profiles that an installer can configure.
- M14 hosted alpha reduces the need for local memory-server installation when a
  user selects hosted mode only.
- M15 hardening and release quality is the natural place to convert this spec
  into signed installers, update tests, platform smoke tests, and support docs.

The installer should not be used to blur local and hosted mode. Hosted mode is a
server-side topology with centralized auth, isolation, secrets, runtime pools,
and memory storage. A local installer may configure hosted client profiles, but
it should not pretend that local process execution has hosted isolation.

## Current landing guidance

Run the default build, test and lint checks. Check the CLI and desktop versions
together with the desktop release dry run. Record installed bytes and native
linkage, then verify a clean archive import and graph reopen.

## Open questions

- Which platform packaging format should be first: macOS package, Homebrew
  formula, signed shell bootstrapper, Windows installer, Linux tarball, or
  AppImage?
- Should the desktop installer embed the local host by default or install it as
  an optional component selected during first run?
- Should `opensymphony update` become a dispatcher that delegates to the package
  manager that originally installed OpenSymphony?
- Should the memory server eventually ship as a separately versioned local
  service when hosted mode is not selected?
- Which health check should be the release gate for managed LadybugDB runtime
  compatibility?
