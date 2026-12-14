# Desktop App Installer And Auto-Update Spec

This spec defines the durable contract for `opensymphony app` desktop bundle
installation and update discovery. It does not define signed installer
packaging or real asset publication.

## Release Index

The release index is a small JSON document. It is the only contract the CLI
needs before choosing a downloadable desktop asset.

```json
{
  "schema_version": 1,
  "assets": [
    {
      "version": "2.7.0",
      "platform": "macos",
      "arch": "aarch64",
      "url": "https://github.com/kumanday/OpenSymphony/releases/download/v2.7.0/opensymphony-desktop-v2.7.0-macos-aarch64.tar.gz",
      "checksum": {
        "algorithm": "sha256",
        "value": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
      },
      "launch_target": {
        "executable": "OpenSymphony",
        "args": []
      }
    }
  ]
}
```

Fields:

- `schema_version`: integer release-index schema version. The current schema is
  `1`.
- `version`: OpenSymphony version carried by the bundle.
- `platform`: Rust target OS string used by the launcher, such as `macos`,
  `linux`, or `windows`.
- `arch`: Rust target architecture string used by the launcher, such as
  `aarch64` or `x86_64`.
- `url`: HTTPS URL for the downloadable bundle archive.
- `checksum`: archive integrity metadata. Schema version `1` requires
  `algorithm: "sha256"` and a lowercase or uppercase hex `value`.
- `launch_target`: launch metadata copied into the installed manifest after the
  bundle is materialized. `executable` is a bundle-relative path and `args`
  defaults to an empty list when omitted.

Unknown top-level and asset fields are ignored by the current contract so a
future publisher can add metadata without breaking old clients. Required fields
above must remain required for schema version `1`.

## Installed Layout

The default install root is:

```text
~/.opensymphony/desktop/
```

`opensymphony app --install-path <dir>` and
`OPENSYMPHONY_DESKTOP_INSTALL_PATH=<dir>` set the install root. The value is not
a bundle directory. The launcher installs or verifies versioned bundles under
that root:

```text
<install-root>/<version>/
  opensymphony-desktop-manifest.json
  <launch-target executable and assets>
```

The hidden `OPENSYMPHONY_DESKTOP_CACHE_ROOT` override remains accepted for
existing smoke tests, but new user-facing docs and scripts should use
`--install-path` or `OPENSYMPHONY_DESKTOP_INSTALL_PATH`.

## Installed Manifest

The installed manifest remains `opensymphony-desktop-manifest.json`. Existing
local bundles stay compatible with the current fields:

```json
{
  "version": "2.7.0",
  "platform": "macos",
  "arch": "aarch64",
  "executable": "OpenSymphony",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
}
```

The installed `executable` is the release-index `launch_target.executable`.
`sha256` is the executable checksum used at launch time; the release index
checksum covers the downloadable archive before installation. A future schema
may add `schema_version`, `source_url`, or launch `args`, but schema version `1`
must continue to read the manifest above so `--bundle-dir` remains compatible.

## Update Prompt Policy

When the installed version is older than a matching release-index asset:

- TTY execution prompts before replacing the installed version and defaults to
  yes when the operator presses Enter.
- TTY execution accepts an explicit no and launches the cached installed bundle
  when it still verifies.
- Non-TTY execution does not prompt and updates by default when a newer
  compatible release is available.
- `--no-update` skips the update check and launches the cached installed bundle
  when it still verifies.

The launcher must never treat a failed prompt read as consent.

For an already verified bundle, HTTP 404 from the default latest-release
index means no update is available. Launch quietly. Report other update
failures, including missing indexes on custom mirrors. A missing versioned
index on a cache miss still permits the source-build fallback.

## Fallback Order

`opensymphony app` resolves a launch target in this order:

1. Use the cached installed bundle for the requested OpenSymphony version when
   the installed manifest verifies.
2. Use a matching prebuilt download from the release index when update policy
   permits it. Cache-miss installs default to the versioned GitHub release for
   the running CLI. Update checks default to the latest GitHub release asset
   named `opensymphony-desktop-release-index.json`; test and mirror flows can
   set `OPENSYMPHONY_DESKTOP_RELEASE_INDEX_URL` for both paths.
3. Use source-build fallback when prerequisites pass.
4. Fail with a clear repair message.

Early local `--bundle-dir <dir>` and `OPENSYMPHONY_DESKTOP_BUNDLE_DIR=<dir>`
remain a smoke-test materialization path. They copy a local expanded bundle into
`<install-root>/<version>/` and then run the same installed manifest checks.

## Source Build Fallback

When no installed bundle verifies and no local `--bundle-dir` is provided, the
launcher may build the selected OpenSymphony desktop version from source. The
default source archive is the matching GitHub tag archive:

```text
https://github.com/kumanday/OpenSymphony/archive/refs/tags/v<version>.tar.gz
```

`OPENSYMPHONY_DESKTOP_SOURCE_ARCHIVE_URL` may override this archive for release
testing or emergency recovery. The fallback checks for Rust/Cargo, Node/npm, a
source archive extractor, and platform desktop/Tauri dependencies before
building. Linux package lists track the official Tauri prerequisites:
<https://v2.tauri.app/start/prerequisites/>.

On Linux, the launcher attempts known package-manager commands for platform
desktop dependencies when `sudo` and a supported package manager are available.
Unsupported or incomplete prerequisite installation fails before building and
prints exact manual commands. macOS and Windows system prerequisite installers
remain manual because they require OS-managed UI or administrator approval.
Windows source builds do not require `cl.exe` to be on `PATH`; Cargo/rustup's
MSVC discovery is allowed to surface the concrete Build Tools error during
`cargo build --locked`.

The source fallback requires the root `package-lock.json`, runs
`npm ci --include=dev` from the source root, builds the desktop crate with
`cargo build --release` from `apps/desktop/src-tauri`, copies the resulting
`OpenSymphony` executable into a staging bundle, writes
`opensymphony-desktop-manifest.json`, verifies the staged bundle, promotes it to
`<install-root>/<version>/`, and then uses the same installed manifest checks as
downloaded or local bundles.

## Path Safety

Install roots and manifest launch paths preserve the existing launcher safety
rules:

- install roots must not contain parent-directory components and must not be
  filesystem roots;
- versioned bundle directories must stay beneath the install root;
- install roots and versioned bundle directories must not be symlinks;
- local `--bundle-dir` materialization refuses symlinked entries;
- manifest executable paths must be relative and must canonicalize inside the
  versioned bundle directory.
