# Graph 4.0 acceptance checklist

Each row lists the closest automated check or rehearsal for the first acceptance case. A related test may cover only part of the scenario. The [verification record](graph-qualification.md) tracks scope limits, provider credentials, machine-specific measurements and release requirements. A local pass does not grant release approval.

| Task | Acceptance case | Evidence |
| --- | --- | --- |
| [910](tasks/osym-910-profile-isolation.md) | Release the original request after switching profiles twice and verify no old content appears. | Profile generation guards, delayed administration response test and live-refresh suite |
| [911](tasks/osym-911-run-selection-lifecycle.md) | Remove a running task and verify all previous actions are disabled. | Selected-run invalidation and live-refresh suite |
| [912](tasks/osym-912-evidence-based-validation.md) | Complete a run with empty evidence and confirm its validation never reads passed. | Gateway validation tests for completed, failed and canceled runs with no checks |
| [913](tasks/osym-913-ladybugdb-native-integration.md) | Inspect the dependency tree, binary and clean installation on each target. | Static arm64 build and dependency inspection. See the release gate for platform coverage |
| [914](tasks/osym-914-typed-graph-schema.md) | Insert two calls with different locations and retry ingestion without duplicating either. | Native CALLS occurrence keys, logical duplicate and exact revision tests |
| [915](tasks/osym-915-graph-service-lifecycle.md) | Interrupt a writer and reopen to the last committed generation. | Transaction rollback, generation fencing, reopen test and killed import rehearsal |
| [916](tasks/osym-916-code-snapshot-persistence.md) | Rename a target and verify affected callers are resolved again while the original snapshot remains available. | Target index reparse, exact revision edges and snapshot membership replay tests |
| [917](tasks/osym-917-graph-consumer-cutover.md) | Compare authorized results and reject mismatched owners across all transports. | Scoped CLI, MCP and gateway suites, including worker grant and sibling repository rejection |
| [918](tasks/osym-918-offline-source-extraction.md) | Extract an archived project without contacting Linear and verify every source is accounted for. | 25-file extraction from a read-only archive. All 183 captures verified without a tracker session |
| [919](tasks/osym-919-verified-graph-activation.md) | Interrupt import twice and verify restart preserves both the existing instance and historical IDs. | Two killed imports, verification, activation and checkpoint on a disposable copy |
| [920](tasks/osym-920-archived-evidence-recapture.md) | Deny tracker access and verify PR evidence remains available without unarchiving tasks. | Offline PR fallback test with unavailable Linear and a mock GitHub client |
| [921](tasks/osym-921-budgeted-knowledge-synthesis.md) | Simulate timeout and restart while verifying the job stays within budget. | Loopback model timeout and durable reservation test |
| [922](tasks/osym-922-seed-review-controls.md) | Stop a partially processed job and verify accepted claims and cost receipts survive. | Cancellation and resume tests, checkpoint recovery, desktop preview and profile reset tests |
| [923](tasks/osym-923-engineering-handoff.md) | Capture a warning after a 450-word plan and confirm it survives in the brief. | Structured handoff parser and long workpad test |
| [924](tasks/osym-924-evidence-verification.md) | Compare an unresolved review and a changed test without fabricating rationale. | Review context, changed test and unsupported rationale regression tests |
| [925](tasks/osym-925-claim-revision-lifecycle.md) | Supersede one statement and retrieve the prior revision with its evidence. | Supersession, expiry, dispute and observation cutoff tests |
| [926](tasks/osym-926-dependency-guidance.md) | Recheck pending predecessors before editing and send only the delta on resume. | Scoped delta test covers availability, withdrawal, unchanged and oversized inputs |
| [927](tasks/osym-927-topic-consolidation-and-feedback.md) | Compare incremental and full rebuilds after a correction and verify private evidence stays private. | Full and incremental managed section comparison plus public projection and feedback checks |
| [928](tasks/osym-928-shared-scene-and-contracts.md) | Round-trip identities across fixture, HTTP and Tauri records. | Fixture, HTTP and Tauri adapter suites and software projection parity with THREE |
| [929](tasks/osym-929-deterministic-layout-worker.md) | Cross the 400 and 10000 node boundaries without losing names, coordinates or selection. | Scale layout and rootless partition tests, retained selection and drag override tests |
| [930](tasks/osym-930-html-in-canvas-drawing.md) | Exercise native and forced overlay rendering at both device scales. | Browser matrix with native Chromium, overlay, injected paint failure and WebKit |
| [931](tasks/osym-931-accessible-graph-interaction.md) | Navigate by keyboard, pinch, pan and Escape with reduced motion and no lost focus. | Pointer cancellation, two-finger zoom, keyboard and reduced motion in the browser matrix |
| [932](tasks/osym-932-knowledge-atlas.md) | Expand a multi-area topic and verify every visible count against search results. | Stale-count check, area drill, search and histogram fixtures |
| [933](tasks/osym-933-knowledge-reader.md) | Follow the five fixture stops and return to the same scroll position. | Fixture connection trace, inspector, search and browser Back and Forward checks |
| [934](tasks/osym-934-code-repository-exploration.md) | Open a symbol and distinguish missing coverage from an empty neighborhood. | Code overview, file outline, symbol detail and partial index cases in the Code Graph suite |
| [935](tasks/osym-935-code-change-investigation.md) | Change a referenced function and verify overlays are scoped to the executing checkout. | Repository-qualified path tests, run overlays, diff tests and dated test-file evidence |
| [936](tasks/osym-936-evidence-traversal-operations.md) | Insert a hidden shortcut and verify visible paths and counts stay unchanged. | Visible-only path tests reject hidden shortcuts and mismatched repositories |
| [937](tasks/osym-937-cross-graph-destinations.md) | Trace from a completed task to a test and back. | Dispatch-to-test evidence test, desktop Local History and cross-surface link tests |
| [938](tasks/osym-938-investigation-history.md) | Exercise Back and Forward after switching surfaces and reject revoked destinations. | Profile reset and navigation checks plus asynchronous detail invalidation tests |
| [939](tasks/osym-939-bounded-aggregation.md) | Filter a 20000-node scene without its bundle root and hover a 5000-neighbor hub. | Rootless 20,000-node partition and 5,000-neighbor hover tests |
| [940](tasks/osym-940-independent-refresh.md) | Hold the tracker request and verify no duplicate run fetches during memory updates. | Live refresh race suite and shared tracker scan tests |
| [941](tasks/osym-941-dispatch-explanation.md) | Saturate capacity and confirm an unblocked task still displays the scheduler reason. | State-capacity assertion on an unblocked waiting issue |
| [942](tasks/osym-942-as-of-exploration.md) | Recapture an old PR and verify the finding never precedes its observation time. | Observation cutoff tests for late proposals and earlier-effective dispatch events |
| [943](tasks/osym-943-recovery-and-knowledge-rehearsal.md) | Check 20 dependency cases and 10 architecture questions against the semantic spec. | 30 synthetic cases and separate historical recovery rehearsal. Blind utility study remains open |
| [944](tasks/osym-944-integrated-graph-qualification.md) | Verify 500 ms interaction, 100 ms selection and 33 ms pan p95 budgets. | Two-scale Chromium and WebKit measurements on the shared fixtures |
| [945](tasks/osym-945-distribution-and-recovery-gate.md) | Exercise backup restore and inspect the shipped binary and lockfile for DuckDB. | Local installation, dependency tree, executable inspection, backup and restore. Distribution signatures remain open |
