# LadybugDB reference architecture for OpenSymphony memory

**Design decision for the next major release · 12 December 2026**

OpenSymphony embeds **one database, LadybugDB**, for project knowledge, evidence,
source registration, code intelligence and historical work relationships. The
Rust memory service owns the graph. The CLI, workers, gateway and desktop share
its scoped operations. A developer can follow a decision to the tests that
specify it, or start at a changed symbol and find the decisions to reconsider.

Use this design for the first end-to-end build and the release candidate.
Remove DuckDB, its build modes and its SQL implementations from that build.
There is no database selector, second catalog, shadow index, dual-write path,
or compatibility implementation of the old storage API. The
[memory guide](../memory.md) describes the shipping release.

## Ownership and persistence

| Authority | Responsibility |
| --- | --- |
| Rust orchestrator | Scheduling, live dependency eligibility, retries, run state and cancellation. The graph records observations for investigation. |
| Tracker, Git, reviews and test systems | Source facts. Record the observed identity, revision, provenance and outcome separately. |
| LadybugDB | Operational record of knowledge, revisions, endorsements, source ownership, snapshots, explicit relationships and capture history. Every online memory query runs here. |
| Private [OKF bundles](okf-memory-spec.md) and pinned source material | Durable interchange and reconstruction of published generations. Preserve the original authored material and unknown fields. Public exports contain only independently publishable evidence. |

A single graph transaction commits a change, its source references, the new
generation and pending export work. Readers can use committed guidance
immediately. A worker renders a versioned private bundle from the committed
generation, verifies its manifest and atomically publishes it. A failed
export remains pending and can be retried from the graph. No request merges
answers from the database and files. An intentional document import creates
a new revision through the same writer. The existing local memory directory
remains intact during upgrade.

Track the live generation and the latest recoverable generation separately.
A complete recovery set includes private OKF content, graph history, registration
and ownership manifests, source digests, schema and extractor versions, and
authorized source snapshots needed to reproduce code coverage. Store secrets
and live grants outside the set. A portable public export cannot restore the
private graph. Before archive or destructive source cleanup, require the
affected capture to be recoverable and satisfy the existing archive checks.
Scheduling and dispatch proceed independently of memory availability.

## A graph of engineering knowledge

Use distinct [LadybugDB node and relationship tables](https://docs.ladybugdb.com/cypher/data-definition/create-table/).
Give each node a deterministic application key scoped to its source identity.
Use native directed relationships for traversal. Put facts about a connection
on that relationship. A fact with its own evidence, review history or lifecycle
gets its own node.

| Entities | Directed connections and meaning |
| --- | --- |
| Project, WorkItem, Capture, Handoff | `WorkItem -DEPENDS_ON→ WorkItem`, `WorkItem -HAS_CAPTURE→ Capture`, `Capture -OFFERS→ Handoff`. Keep tracker origin and observation time. |
| Subject, Claim, ClaimRevision | `Subject -HAS_CLAIM→ Claim -HAS_REVISION→ ClaimRevision`. `WorkItem -REPORTED→ ClaimRevision` records origin. `Handoff -RECOMMENDS→ ClaimRevision` identifies the actual statement delivered. |
| ClaimRevision, Evidence, Review, CheckRun | `SUPPORTED_BY` cites a specific observation. `SPECIFIED_BY` points to a test symbol. `CheckRun -EXECUTED→ SymbolVersion` requires an observed result at the relevant commit. `Review -ASSESSES→ ClaimRevision` records a judgment. |
| ClaimRevision, ClaimRevision | `SUPERSEDES` goes from the accepted replacement to the displaced revision. `CONTRADICTS` keeps both sources until resolution. Preserve explicit rationale, exceptions and negative results. |
| Repository, Snapshot, FileVersion, SymbolVersion | `Repository -HAS_SNAPSHOT→ Snapshot -INCLUDES→ FileVersion -DECLARES→ SymbolVersion`. `ClaimRevision -APPLIES_TO→ SymbolVersion` binds guidance to verified code. |
| SymbolVersion, ReferenceHint | `CALLS` and `REFERS_TO` connect resolved versions. `HAS_HINT` retains an external, ambiguous or uncovered reference and its location. Hints cannot participate in a verified path. |
| Source, GrantScope, Evidence, PullRequest | `OWNS` and `IN_SCOPE` preserve source-specific access. `IMPLEMENTS` requires a verified issue association. `MENTIONS` and `TOUCHED` are discovery hints. A pull request key includes the provider and repository. |
| WorkItem, Usage, ClaimRevision | `WorkItem -HAS_USAGE→ Usage -APPLIED→ ClaimRevision` records the plan step or test changed. Retrieval, challenge and dismissal are distinct observations. |

Keep all [handoff and review semantics](semantic-project-memory.md) on this
model. A claim revision carries its kind, applicability, statement, consequence,
verification step, optional stated rationale and effective interval. A review
or supersession records a new event. Preserve the prior state for queries as
known at a given time. Resolve the active statement for the selected repository
revision and permitted evidence. A later file change may require review even
when the original capture is unchanged.

**Identity rules.** Use canonical repository IDs, tracker authority and
internal work-item IDs, bundle-qualified concept paths and immutable revision
keys. A file version includes repository, path, content hash and analysis
fingerprint. A symbol version includes its file version, qualified identity
and declaration discriminator. Preserve stable lineage only when verified.
Keep the displayed name separate. Use a snapshot key that includes the
commit and analysis fingerprint. A relationship's identity includes kind,
typed endpoints, source owner, occurrence or locator, and validity. Multiple
call sites between the same symbols remain distinct.

LadybugDB does not enforce primary keys on relationships. The serialized
writer deduplicates each batch by that application key, checks for an existing
match and records the ingestion ID in the transaction. Retries have no
additional effect. Treat a repeated key with different content as a conflict.
Internal database row and edge IDs must never escape as durable identities.

## How a dependent task gets an answer

For the [provider example](semantic-project-memory.md#one-change-two-useful-answers),
the following pattern connects the consumer, predecessor, finding, test and
supporting source. It shows the shape of the path. Production queries must
also bind the authorized owners, valid revision set and result limits below.

```cypher
MATCH (consumer:WorkItem {id: $consumer})-[:DEPENDS_ON]->(prior:WorkItem)
      -[:REPORTED]->(finding:ClaimRevision)-[:SPECIFIED_BY]->(test:SymbolVersion),
      (finding)-[:SUPPORTED_BY]->(e:Evidence)
WHERE finding.active = true
RETURN prior.id, finding.id, test.id, e.id
ORDER BY prior.id, finding.id, test.id, e.id
```

The agent sees the trigger, action, reason and check first. The Knowledge
Graph shows the same statement and supporting path. The Code Graph opens
the exact test revision. Starting at the test and traversing the incoming
relationships identifies what a change could invalidate. Both directions
refer to the same stored assertion.

Use Rust domain operations for dependency guidance, subject history, evidence
paths, affected decisions, symbol neighborhoods, changed revisions, scoped
search and operational reports. Each operation owns its parameterized Cypher,
result conversion, authorization and work budget. Clients supply typed
selectors. Keep raw Cypher, arbitrary paths and extension management private
to the service.

1. Bind a request to the authenticated grant, project set, source owners,
   repository revisions, policy epoch and graph generation. Resolve requested
   identifiers inside that scope.
2. Restrict every expansion to authorized nodes, relationships and evidence.
   Use constrained [recursive matches](https://docs.ladybugdb.com/cypher/query-clauses/match/)
   where all predicates can be applied during expansion. Otherwise use bounded
   one-hop queries for each frontier. Compute shortest paths, rankings and
   aggregates only over the permitted frontier. A hidden shortcut must not
   change a visible path or count.
3. Apply direction, predicate, depth, visited-node, edge, time and response
   budgets. Direct typed matches serve routine handoffs. Avoid unbounded
   walks and one query per symbol. Keep alternative paths deterministic.
4. Recheck the grant before returning. Include graph generation, evidence
   locators, repository revisions, resolution status, coverage and truncation.
   Invalidate caches and pending responses on withdrawal or scope change.
   Reauthorize every detail request. A disconnected graph yields an explicit
   unavailable result. Never serve another profile's answer.

## Service lifecycle and updates

The instance memory service owns one writable [database object](https://docs.ladybugdb.com/concurrency/).
Use a serialized mutation queue, bounded read connections from that object
and blocking execution outside async scheduling tasks. Keep related reads
inside one [read transaction](https://docs.ladybugdb.com/cypher/transaction/).
A running instance serves CLI reads and writes. With the service stopped,
a local command may take the instance lock and open the graph for the
command's lifetime. A read command opens an existing graph read-only.
Reject concurrent ownership. Leave schema creation and upgrades to startup
and explicit administration.

Set an explicit buffer pool and thread budget for the instance. Start release
measurements at 128 MiB and two execution threads. Treat these as test inputs.
The pool size does not bound total process memory. Bound queued requests,
cancel expired reads and monitor checkpoint progress, pending exports, graph
size and ingest failures. Never hold an open write transaction while fetching
sources, parsing code or waiting on a model.

**Capture.** Validate source identity, terminal evidence and the handoff,
then commit one idempotent mutation. Emit updates only after commit. Deliver
the handoff before optional synthesis. A delayed extraction must match the
expected source digest, claim revision and policy epoch at publication.
Topic sync reads accepted, applicable revisions for each affected subject.
Record publication and archive receipts with their source generation.

**Code.** Parse the approved Git tree outside the writer. Stage immutable
versions and membership in bounded batches using [bulk ingestion](https://docs.ladybugdb.com/import/).
Reuse unchanged file versions. A resolution can change when a different
file changes. Re-resolve affected callers and bind resolved edges to the
snapshot in which they were verified. Store coverage, diagnostic and skipped
file records. Publish the completed snapshot and update the repository head
in a single transaction after checking the expected parent and configuration.
A failed build leaves the served head intact. Readers follow published
membership only. Garbage collection protects all retained snapshots, claims
and citations. A run overlay stays private to the verified checkout and
expires with its grant.

**Search and reporting.** Resolve exact names and scoped keys first, then
rank authorized text matches and typed neighbors. Include explicit match
reasons. Compute counts and history from graph events, including capture
warnings, review states, source freshness, unresolved calls and sync status.
Use bounded Cypher aggregations and generation-specific summary nodes where
measurements justify them. Keep the core path independent of optional
extensions. No analytics database ships alongside the graph.

**Recovery.** Fail closed on unreadable storage or a failed log replay. Preserve
the affected files for diagnosis. Reopen a verified checkpoint or restore the
latest complete recovery set into a fresh directory. Rebuild authorized code
snapshots, verify application keys, scopes, digests, representative answers
and unresolved references, and report any generation gap before activation.
An unverified generation cannot become the current head.

## Replacing the backend

The following are requirements for one release artifact. Each subsystem
uses the same LadybugDB store, including the first integration test.

| Area in the [reviewed tree](https://github.com/kumanday/OpenSymphony/tree/eec821a867b8ddabbcc806da695cb0cc2c519517) | Required change |
| --- | --- |
| `opensymphony-memory` | Replace the SQL schema, migrations, connection pool, issue-row catalog and query helpers. Implement graph ownership, schema, typed ingestion, scoped traversal, snapshot publication, history, export and recovery inside the existing module boundary. |
| `opensymphony-cli`, gateway and worker tools | Route all reads and mutations through the graph service. Remove direct SQL, old file probes and stale configuration defaults. Return a clear schema mismatch to unsupported clients. |
| Gateway schema, generated TypeScript, desktop and web | Release the graph contract and consumers together. Include typed paths, revision keys and coverage. Keep layout and navigation in the [shared visualization engine](graph-visualization-engine.md). Clients never open the graph file. |
| Dependencies and distribution | Remove `duckdb`, `libduckdb-sys`, the bundled and prebuilt feature flags, native downloads, aliases, CI caches and environment variables. Regenerate lockfiles and check transitive dependencies, shipped archives, examples, scripts, release jobs and developer instructions. |
| Operational surfaces | Replace SQL fixtures, readiness probes, writer coordination, status, diagnostics, backup, restore and operator documentation. Preserve independent scheduler and live code access boundaries. |

Pin the [Rust binding](https://docs.rs/crate/lbug/0.23.1) and matching
[native release](https://github.com/LadybugDB/ladybug/releases/tag/v0.23.1)
by version and digest per platform. Use a single static engine in the default
binary. Disable unused features and runtime extension downloads. Record the
native version, storage format and graph schema separately. Verify build
inputs, native dependencies and clean-machine startup, including OpenSSL
resolution on macOS. Test the published Cargo installation as well as
distributed bundles. Keep desktop tooling out of the CLI build.

## One-way upgrade

1. **Inventory before shutdown.** Enumerate each registered source and its
   ownership, work relationships, capsules, edited content, history, citations,
   changed files, review and check evidence, archive and sync receipts, code
   revisions and coverage. Classify each as exported, reproducible from a
   pinned source, deliberately expired by policy or missing. A public OKF
   export alone is insufficient.
2. **Freeze and extract offline.** Stop writers, retain a verified backup
   and use the source release's export tools or a separately run migration
   utility to extract private documents and database-only facts. Keep the
   utility outside the new product, dependency graph and install path.
   It emits versioned, checksummed artifacts. Resolve unknown owners and
   unaccounted records before cutover. Never infer an accepted decision from
   an issue summary.
3. **Build the new graph.** The new release consumes the recovery artifacts
   and authorized repository revisions. Validate paths, identities, scope
   intersections and digests. Bulk-load nodes before edges into a fresh
   LadybugDB location. Preserve unknown document fields and record missing
   targets explicitly. Verify every imported identity and edge, with
   explained transformations for duplicates or derived data.
4. **Verify, then activate.** Run the release checks below before switching
   the instance pointer atomically. Preserve the original files untouched.
   On failure leave the original instance selected. Before accepting new
   writes, a release rollback restores the prior binary and backup together.
   After new writes, preserve the latest graph and export its delta first.
   Require explicit reconciliation before restoring an earlier state. Never
   silently discard post-cutover knowledge.

## Release acceptance

- **One engine.** Inspect Cargo features, dependencies, native linkage,
  package contents and a clean installation per supported platform. Enforce
  zero DuckDB code, libraries, loaders or required installations. Report
  installed and compressed bytes, clean build time, startup, idle and peak
  memory against the shipping release. A dependency swap alone establishes
  no size saving.
- **Useful knowledge.** Run the [held-out evaluation](semantic-project-memory.md#how-to-prove-that-the-change-helps)
  on the release build. Verify a predecessor handoff, a disputed decision,
  a later correction, a retired warning and a routine task with no lesson.
  Trace from each accepted statement to evidence and back from a changed
  symbol to affected decisions.
- **Integrity.** Test repeated import, duplicate and parallel edges, a rename,
  partial coverage, a failed snapshot, concurrent readers, cancellation,
  disk exhaustion and process exit around commit, checkpoint, export and
  activation. Restore on a clean instance. Require exact scopes, accepted
  knowledge, history and recovery generation, with every gap accounted for.
- **Isolation.** Include colliding PR numbers, hidden intermediate nodes,
  revoked sources, stale profiles, work-item-only access, public exports and
  cross-repository runs. Verify identical visible results with and without
  hidden records. Test cache, search, graph, detail, CLI and MCP independently.
- **Operational load.** Exercise large repositories, many revisions,
  high-degree nodes and simultaneous indexing, capture and exploration.
  Measure p50 and p95 through the Rust service, time to first usable desktop
  view, throughput and memory under sustained writes. Enforce the release
  team's resource and latency budgets. A failed gate holds the release.
  Fix the graph implementation and rerun the failing workload.
