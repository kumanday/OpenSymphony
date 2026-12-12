# Graph implementation and verification record

**Development build 4.0.0 · 12 December 2026 · macOS arm64**

The local integration branch starts at `eec821a8`. The [upgrade and recapture
guide](graph-upgrade.md) describes the operator workflow. The [task
manifest](tasks/graph-native-intelligence-v4-task-package.yaml) identifies the
work below. Keep the release gate open.

## What the rehearsal established

A read-only export of the OpenSymphony project archive produced 25 digested
files. The destination was disposable. Import, verification and activation
ran against the same manifest, followed by a fresh process and two offline
seed batches. The original database SHA-256 still matched both exports after
testing. Temporary copies were removed.

| Measure | Local observation |
| --- | ---: |
| Captures verified | 183 |
| Archived captures | 169 |
| Issue-to-PR associations | 273 |
| Distinct PR URLs | 181 |
| Issues without a stored PR | 8 |
| Code snapshots | 2 |
| File memberships | 806 + 821 |
| Analyzed members | 200 + 386 |
| Analyzed members lacking matching archived file facts | 0 |
| Captures processed across restart | 100 + 83 |
| Issues with a recorded recovery gap | 46 |
| Pending suggestions | 269 |
| Issues represented by suggestions | 93 |
| Distinct suggested passages | 193 |
| Real project approvals or model calls | 0 |

The eight missing links form one subset of the recovery gaps. Other gaps
include unavailable local merge evidence. An analyzed member can reuse
matching facts from a prior revision. Deliberately skipped files count toward
membership. Uniqueness here means distinct text. One quoted passage can
support several issues. These counts measure extraction coverage. Human
review and a held-out comparison are still required to assess accuracy
and downstream value.

## Implementation coverage

The [task checklist](graph-acceptance.md) maps each case to its verification.

| Work items | Available locally | Remaining work for acceptance |
| --- | --- | --- |
| 910–912 | Profile and layout generation guards, selection invalidation, unconfirmed-run action gating, unknown validation status when no checks were observed | Prove revision-matched command evidence across each harness and all reconnect races |
| 913–917 | LadybugDB binding, native schema, shared instance handle, serialized transactions, capture and source ownership, file membership, call and hint edges, CLI, MCP and gateway reads | Some code reads materialize a revision in memory. Measure bounded service queries, remote generation publication, sustained concurrent writes and all sibling-source combinations |
| 918–919 | Separate read-only extractor, checksums, staged import, verified identities and files, fail-if-present activation | Multi-owner archives need owner-specific extraction. Test crash, disk exhaustion, backup restore, reconciliation after new writes and source-registration history |
| 920–922 | Stored links and summaries, local Git, opt-in GitHub reads, bounded discovery, profile reservations, CLI jobs and review | Direct archive-aware Linear enrichment, desktop job management, live in-flight cancellation, billing reconciliation and live-provider qualification |
| 923–927 | Parsed handoff nodes, quote checks, review transitions, observation log, scoped context, graph results and private docs | Full claim conflict and expiry rules, evidence authority by review disposition, usage feedback, automatic affected-topic regeneration and held-out utility evaluation |
| 928–931 | Shared Canvas 2D scene, stable layout, pooled interactive HTML, native and overlay paint, spatial lookup, keyboard exploration, selection and camera controls | Broader accessibility checks, platform pointer and font parity, automatic paint-failure recovery and scale measurements |
| 932–935 | Search, paging, area drill, reader, connected records, timeline highlights, code modes, confidence and snapshot comparison | Complete facet and date histogram UX, richer on-map callouts, test impact and accepted-decision annotations in code diffs |
| 936–938 | Repository-qualified file evidence, cross-surface links, bounded paths on the visible projection, inspection history with query, dates, scroll and camera | Server-side traversal across multiple projections, precise historical symbol destinations and focus restoration through late asynchronous detail loads |
| 939–942 | Label cap, community counts, shared in-flight tracker scans, independent refresh, scheduler snapshot reasons, local capture and review history | High-degree aggregation budgets, persisted scheduler decisions, unified historical replay and comparison across all three views |
| 943–945 | Disposable archive rehearsal, browser checks on both paint paths and release-version dry run | Signed packaged installs, complete recovery drill, release footprint and latency measurements, held-out evaluation and cross-platform approval |

## Local test results

| Check | Result |
| --- | --- |
| Rust, locked dependencies, two test threads | 2,250 passed, 11 ignored, zero failures across 38 result summaries |
| Rust formatting and all-target Clippy | Passed with warnings denied |
| TypeScript and web and desktop builds | Passed |
| Jest with Chromium selected explicitly | 764 passed in 43 suites |
| Offline GitHub and HTTP extraction fixtures | Two passed |
| Desktop packaging | Version and command dry run passed |
| Planning manifest | 36 tasks in nine milestones and 16 dependency waves |

A four-thread run failed the ACP unprompted-session retry assertion once.
The isolated rerun, a two-thread library rerun and the final full two-thread
run all passed. The cause of the intermittent result remains unconfirmed.

## Verification procedure

- Run `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test --locked --no-fail-fast -- --test-threads=2`. The native Rust
  regression cases cover source withdrawal, conflict, scoped path retrieval,
  rollback, archive corruption, review and history. Engine-specific SQL tests
  were removed during the swap. The replacement cases cover selected
  observable behavior. Full equivalence with all former storage tests remains
  to be established.
- Run `python3 tools/offline-memory-extract/test_seed.py` after building the
  CLI. A local GitHub CLI fixture exercises a linked PR, missing-link discovery
  and rejection of a similarly numbered issue. A loopback HTTP fixture checks
  preview, one accepted proposal, a failed response, reservation retention,
  resume, historical cutoff and retirement.
- Run `npm run type-check` and `npm test -- --runInBand --silent --detectOpenHandles`
  with the installed Chromium path. Check the shared desktop workbench in
  Chromium at 1440 × 940. The default selected `drawable` and `&nohic` selected
  `overlay`. Both rendered the 88-node knowledge fixture and three-node code
  overview, drilled to 16 knowledge records, cleared the seven old area
  buttons and followed a connection in the inspector. The fixture checks use
  built web assets. They do not exercise the packaged Tauri webview.
- Run `npm run package:release --workspace=@opensymphony/desktop -- --dry-run`.
  The local result selected 4.0.0 for macOS arm64. `cargo tree --locked
  --edges normal` included `lbug 0.23.1` and excluded DuckDB. `otool -L` on
  the development executable showed system libraries only. `cargo package
  --allow-dirty --list` included the schema and excluded the offline extractor.
  The development executable used locally supplied native headers, a static
  LadybugDB archive and OpenSSL. No signed release or size comparison was
  produced.
