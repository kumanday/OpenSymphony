# Graph 4.0 acceptance checklist

Use each task’s first acceptance case as its minimum regression check. The [verification record](graph-qualification.md) tracks scope limits, provider credentials, machine-specific measurements and release requirements. A local pass does not grant release approval.

| Task | Acceptance case | Evidence |
| --- | --- | --- |
| [910](tasks/osym-910-profile-isolation.md) | Release the original request after switching profiles twice and verify no old content appears. | Pending |
| [911](tasks/osym-911-run-selection-lifecycle.md) | Remove a running task and verify all previous actions are disabled. | Pending |
| [912](tasks/osym-912-evidence-based-validation.md) | Complete a run with empty evidence and confirm its validation never reads passed. | Pending |
| [913](tasks/osym-913-ladybugdb-native-integration.md) | Inspect the dependency tree, binary and clean installation on each target. | Pending |
| [914](tasks/osym-914-typed-graph-schema.md) | Insert two calls with different locations and retry ingestion without duplicating either. | Pending |
| [915](tasks/osym-915-graph-service-lifecycle.md) | Interrupt a writer and reopen to the last committed generation. | Pending |
| [916](tasks/osym-916-code-snapshot-persistence.md) | Rename a target and verify affected callers are resolved again while the original snapshot remains available. | Pending |
| [917](tasks/osym-917-graph-consumer-cutover.md) | Compare authorized results and reject mismatched owners across all transports. | Pending |
| [918](tasks/osym-918-offline-source-extraction.md) | Extract an archived project without contacting Linear and verify every source is accounted for. | Pending |
| [919](tasks/osym-919-verified-graph-activation.md) | Interrupt import twice and verify restart preserves both the existing instance and historical IDs. | Pending |
| [920](tasks/osym-920-archived-evidence-recapture.md) | Deny tracker access and verify PR evidence remains available without unarchiving tasks. | Pending |
| [921](tasks/osym-921-budgeted-knowledge-synthesis.md) | Simulate timeout and restart while verifying the job stays within budget. | Pending |
| [922](tasks/osym-922-seed-review-controls.md) | Stop a partially processed job and verify accepted claims and cost receipts survive. | Pending |
| [923](tasks/osym-923-engineering-handoff.md) | Capture a warning after a 450-word plan and confirm it survives in the brief. | Pending |
| [924](tasks/osym-924-evidence-verification.md) | Compare an unresolved review and a changed test without fabricating rationale. | Pending |
| [925](tasks/osym-925-claim-revision-lifecycle.md) | Supersede one statement and retrieve the prior revision with its evidence. | Pending |
| [926](tasks/osym-926-dependency-guidance.md) | Recheck pending predecessors before editing and send only the delta on resume. | Pending |
| [927](tasks/osym-927-topic-consolidation-and-feedback.md) | Compare incremental and full rebuilds after a correction and verify private evidence stays private. | Pending |
| [928](tasks/osym-928-shared-scene-and-contracts.md) | Round-trip identities across fixture, HTTP and Tauri records. | Pending |
| [929](tasks/osym-929-deterministic-layout-worker.md) | Cross the 400 and 10000 node boundaries without losing names, coordinates or selection. | Pending |
| [930](tasks/osym-930-html-in-canvas-drawing.md) | Exercise native and forced overlay rendering at both device scales. | Pending |
| [931](tasks/osym-931-accessible-graph-interaction.md) | Navigate by keyboard, pinch, pan and Escape with reduced motion and no lost focus. | Pending |
| [932](tasks/osym-932-knowledge-atlas.md) | Expand a multi-area topic and verify every visible count against search results. | Pending |
| [933](tasks/osym-933-knowledge-reader.md) | Follow the five fixture stops and return to the same scroll position. | Pending |
| [934](tasks/osym-934-code-repository-exploration.md) | Open a symbol and distinguish missing coverage from an empty neighborhood. | Pending |
| [935](tasks/osym-935-code-change-investigation.md) | Change a referenced function and verify overlays are scoped to the executing checkout. | Pending |
| [936](tasks/osym-936-evidence-traversal-operations.md) | Insert a hidden shortcut and verify visible paths and counts stay unchanged. | Pending |
| [937](tasks/osym-937-cross-graph-destinations.md) | Trace from a completed task to a test and back. | Pending |
| [938](tasks/osym-938-investigation-history.md) | Exercise Back and Forward after switching surfaces and reject revoked destinations. | Pending |
| [939](tasks/osym-939-bounded-aggregation.md) | Filter a 20000-node scene without its bundle root and hover a 5000-neighbor hub. | Pending |
| [940](tasks/osym-940-independent-refresh.md) | Hold the tracker request and verify no duplicate run fetches during memory updates. | Pending |
| [941](tasks/osym-941-dispatch-explanation.md) | Saturate capacity and confirm an unblocked task still displays the scheduler reason. | Pending |
| [942](tasks/osym-942-as-of-exploration.md) | Recapture an old PR and verify the finding never precedes its observation time. | Pending |
| [943](tasks/osym-943-recovery-and-knowledge-rehearsal.md) | Check 20 dependency cases and 10 architecture questions against the semantic spec. | Pending |
| [944](tasks/osym-944-integrated-graph-qualification.md) | Verify 500 ms interaction, 100 ms selection and 33 ms pan p95 budgets. | Pending |
| [945](tasks/osym-945-distribution-and-recovery-gate.md) | Exercise backup restore and inspect the shipped binary and lockfile for DuckDB. | Pending |
