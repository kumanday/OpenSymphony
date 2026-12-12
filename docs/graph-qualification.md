# Graph implementation and verification record

**Development build 4.0.0 · 12 December 2026 · macOS arm64**

The local integration branch starts at `eec821a8`. The [upgrade and recapture
guide](graph-upgrade.md) describes the operator workflow. The [task
manifest](tasks/graph-native-intelligence-v4-task-package.yaml) identifies the
work below. Keep the release gate open.

## What the rehearsal established

A read-only export of the OpenSymphony project archive produced 25 digested
files. The [recovery drill](../tools/offline-memory-extract/rehearse.py)
used a disposable Git checkout and the original object store for read access.
The importer was killed twice before activation. Import, verification and
activation then ran against the same manifest, followed by two offline
seed batches and checkpoint verification. The original database SHA-256
matched the export after testing.

| Measure | Local observation |
| --- | ---: |
| Captures verified | 183 |
| Captures carrying repository scope | 183 |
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

The [acceptance record](graph-acceptance.md) maps each of the 36 work items
to its closest regression or rehearsal. The following distinctions matter
when interpreting the checks.

| Scope | What the implementation verifies | Additional release evidence |
| --- | --- | --- |
| 910–912 | Profile and layout generation guards, selection invalidation, action gating, unknown validation without observed checks | Record revision-matched command outcomes from each live harness before reporting a passing result |
| 913–917 | One LadybugDB engine, typed edges, serialized writers, generation-fenced read cache, native snapshot summaries and directory reads | Load-test sustained concurrent writes and full-revision detail queries on large repositories |
| 918–919 | Offline multi-owner inventory, verified staged import, exclusive activation, checkpoint and restore | Rehearse low disk space and abrupt host loss on each shipping filesystem |
| 920–922 | Optional read-only Linear and GitHub enrichment, local Git, extraction limits, timeout reservations, CLI and desktop controls | Validate enterprise provider policy and live metering separately from loopback tests |
| 923–927 | Structured dependency handoffs, scoped refresh, disputes, expiry, replacements, topic rebuild and feedback | Blindly evaluate held-out historical tasks before adopting an extraction policy |
| 928–935 | Shared Canvas 2D projection, native and overlay HTML, accessible controls, facets, dates, symbol detail, coverage and diff views | Check assistive technology, fonts and native pointer behavior on each shipping platform |
| 936–938 | Bounded visible paths and private task-to-file-to-symbol traversal, dated evidence and investigation history | A historical entry opens the current destination. Check the recorded revision before assuming the current symbol is equivalent |
| 939–942 | Community pages, label budget, shared requests, scheduler reasons, observation history and date comparisons | History records published changes and can have gaps if an observer falls behind |
| 943–945 | Destructive fault tests confined to disposable copies, retrieval corpus, browser measurements and local installer checks | Distribution signing, platform matrix and production approval remain release gates |

## Retrieval exercise

`graph_private_transfer_corpus` builds independent synthetic predecessor and
consumer pairs and a separate architecture set in a temporary LadybugDB
database. The baseline has no accepted claims. It must withhold all
20 candidate actions. After fixture review the first guidance entry must
contain the expected action and a test locator. Each architecture query
must return the expected rationale and PR locator in the first hit.
Public search must return none of the private advice.

All 20 dependency checks and 10 architecture checks passed. The exercise
exposed a search tie between an exact subject and unrelated words in
separate clauses. Phrase matches now win those ties. No model calls were
made. This is deterministic retrieval coverage. It cannot establish
reviewer accuracy, transfer to real downstream tasks or model benefit.
The [pilot protocol](specs/semantic-project-memory.md) calls for independent
historical questions and blind human scoring.

## Adoption across repositories

Build the CLI and supply a local checkout of the matching
[template](https://github.com/kumanday/OpenSymphony-template/pull/9). Use
Python 3.11 or later, Git and the DuckDB CLI on the offline test host.

```sh
OPENSYMPHONY_TEMPLATE_DIR=/path/to/OpenSymphony-template \
  python3 -B tools/offline-memory-extract/test_adoption.py -v
python3 -B tools/offline-memory-extract/test_seed.py
```

The first suite initializes a disposable repository through a loopback
template server. It checks the selected branch, unchanged repeat upgrade,
private files, workpad and merged PR fields, retrieval through a saved
dependency and public topic output. Before capture it passes a public draft
through the local PR linter and checks rejection of a workpad and a simulated
credential without echoing the input. A second repository has a customized
workflow and a checkpointed DuckDB fixture. Preview and repeated application
preserve the project steps. The four migration phases recover the archived
issue in LadybugDB and leave the original checksum unchanged.

The recovery suite substitutes a GitHub CLI fixture and runs without a
Linear credential. It tests late structured entries, rejected sensitive
content, missing links, review gating and retrieval after approval. These
tests use synthetic workpads and provider responses. They make no live
tracker writes or claims about production adoption.

## Local verification

Run these from the repository root with the pinned native dependency.
Use a dedicated checkout and private export for the recovery drill.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --no-fail-fast -- --test-threads=2
cargo build --locked
python3 -B tools/offline-memory-extract/test_seed.py
python3 -B tools/offline-memory-extract/rehearse.py target/debug/opensymphony "$ARCHIVE" kumanday/OpenSymphony
npm run type-check
npm test -- --runInBand --silent --detectOpenHandles
node scripts/validation/graph-browser.mjs
node scripts/validation/graph-browser.mjs --webkit
npm run package:release --workspace=@opensymphony/desktop -- --dry-run
```

The browser exercise uses the built desktop `?fixtures` workbench at
1440 × 940 and both device scales. Chromium checks native HTML drawing,
forced overlay and injected paint failures. WebKit uses the overlay.
Selection measures input to the next frame callback over 40 selections.
Pan measures synchronous pointer handling over 32 samples. It excludes
display presentation. Shared CI runners report latency separately and
still fail functional assertions.

[Knowledge map](images/graph-v4-knowledge.png) ·
[Evidence trace](images/graph-v4-investigation.png) ·
[Code map](images/graph-v4-code.png)

## Measurements

| Check | Local result |
| --- | --- |
| Rust with locked dependencies | 2,279 passed, 11 ignored, zero failures |
| Formatting and all-target Clippy | Passed with warnings denied |
| Desktop Tauri release tests | 42 unit and 5 integration tests passed |
| Type checking, web and desktop builds | Passed |
| Jest with Chromium | 770 passed in 45 suites |
| Synthetic recovery and provider fixtures | Four passed with the local v4 CLI |
| Fresh and existing project adoption | Both disposable repository tests passed |
| Manifest | 36 tasks in nine milestones and 16 dependency waves |
| Installer | Version 4.0.0, fresh cache and second verification passed on macOS arm64 |

The ACP evidence-flood test hit its prompt timeout once under parallel build
load. It passed in the subsequent two-thread full run. The cause is
unconfirmed. The working tree's native library was the 0.23.1 static archive
with matching headers and OpenSSL. The packaged CLI dependency tree,
linked libraries and lockfiles showed no DuckDB runtime. The Cargo source
package includes the graph schema and excludes the offline extractor and
proof images. The desktop was packaged and installed with a local ad hoc
signature. These results establish neither distribution trust nor a signed
end-user launch.

The fixture run used 88 knowledge nodes and 25 code nodes. Across device
scales 1 and 2, the largest measured times in milliseconds were as follows.

| Browser | First usable map | Selection p95 | Pan handler p95 |
| --- | ---: | ---: | ---: |
| Chromium | 88.6 | 17.4 | 1.5 |
| WebKit | 98 | 34 | 2 |
| Budget | 500 | 100 | 33 |

### Release CLI comparison

The [probe](../scripts/validation/graph-footprint.py) ran three times per
binary on one machine using temporary Git repositories. The table uses the
median of those runs. Each command sample contains 30 subprocesses after
the first invocation. The server starts with a new memory configuration.
Health readiness includes loopback polling. Resident set size was sampled
one second after readiness. Peak refers to the same short server lifetime.

| Measure | v3 at `eec821a8` | v4 |
| --- | ---: | ---: |
| Executable bytes | 93,280,544 | 77,951,488 |
| Gzip bytes at level 6 | 29,255,640 | 25,649,954 |
| Help median / p95 in ms | 17.35 / 18.43 | 9.74 / 10.81 |
| Memory status median / p95 in ms | 18.55 / 19.58 | 10.84 / 12.31 |
| First healthy response in ms | 120.18 | 257.04 |
| Idle and peak RSS in KiB | 57,216 | 95,728 |

The v4 executable was 16.4% smaller. The new server needed about 137 ms
more to become healthy and retained about 38 MiB more memory. Keep both
costs visible in the release decision. The initial clean target builds took
13 min 57 s for v3 and 8 min 10 s for a development revision of v4.
They ran concurrently with different job limits, bundled DuckDB source and
a prebuilt LadybugDB archive. Those times do not support a controlled
build-speed comparison.
