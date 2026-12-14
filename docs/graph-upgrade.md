# OpenSymphony 4 graph upgrade

Run the [qualification checks](#release-qualification) on a private copy before upgrading an existing project.

## What the operator gets

The memory server holds one native LadybugDB database per instance. Its
writer commits the capture, ownership, predecessor edges, PR citations,
changed paths and handoffs together. A code snapshot links immutable file
versions to declarations, resolved calls and unresolved hints. Code and issue
records meet at a repository-qualified path. A changed file indicates overlap.
Only explicit evidence can support a claim about a symbol.

Inspect the [schema](../crates/opensymphony-memory/src/schema.cypher) and
[storage code](../crates/opensymphony-memory/src/store.rs). In the source
checkout, `.cargo/config.toml` selects `LBUG_VERSION=0.23.1`. When preparing
a release, pin that native version in the build environment too. To use
verified local artifacts, set `LBUG_LIBRARY_DIR` and `LBUG_INCLUDE_DIR` to the
matching static library and headers and `OPENSSL_DIR` to the matching OpenSSL
prefix. Build the root binary with `cargo build --locked`. Keep application
credentials out of the build.

## Upgrade the instructions in each checkout

The graph migration moves evidence. The workflow update teaches agents when
to use it and what to capture. Run both in the destination copy before
dispatching work. In a multi-repository installation, run the workflow
update in each initialized project with the v4 CLI.

```sh
opensymphony update --memory-directives --dry-run
opensymphony update --memory-directives
git diff -- WORKFLOW.md
opensymphony update --memory-directives --dry-run
```

This offline option requires `WORKFLOW.md` and `config.yaml`. It adds a
versioned prompt block and, for a standard workpad, an optional handoff
section before Notes. A custom workflow without a workpad receives the
standalone instructions. The stock planning and file discovery steps refer
to the new block. Edited steps, YAML, target branch and review settings stay
in place. A second run reports that the instructions are present. The command
does not load the store, install a binary, contact GitHub or refresh skills.

Keep custom directions outside the managed section. If a handoff already
exists, reconcile its wording with the [bundled instructions](../crates/opensymphony-cli/src/memory_directives.md).
Resolve incomplete or edited markers, duplicate headings and merge conflicts
in the working copy. Preview again. Preserve custom guidance before removing
any overlap. Keep the workflow change in a separate commit for rollback.

Compare your [memory skill](../.agents/skills/opensymphony-memory/SKILL.md)
and [PR template](../.github/pull_request_template.md) with the v4 handoff
format. Port just the relevant parts if customized. Plain `opensymphony update`
refreshes template-managed skills and can replace local edits. It leaves the
workflow and PR template alone. A new `opensymphony init` fetches the template
repository's `main` branch. Coordinate the template and CLI release so that
the matching template is on `main` before directing new users to initialize.

## Upgrade a copy first

1. Stop writers. Back up the complete instance, including configuration,
   source snapshots, Markdown, code worktrees and the checkpointed v3 catalog.
   Preserve the v3 executable. Compare the source digest with a trusted backup.
2. Run the separate [extractor](../tools/offline-memory-extract/extract.py)
   on the old host with Python 3.11+ and a compatible DuckDB CLI. It uses
   read-only SQL and refuses a live WAL. Give it an empty destination outside
   the vault. Protect it as private project data. Verify the provider-qualified
   name against the repository remote and the stored code repository ID.
3. In a disposable copy of the project, keep the capsule files and set
   `index_path: .opensymphony/memory/memory.lbug` in the selected memory YAML.
   A fresh project can start with `opensymphony memory init`. Use a new graph
   path. Leave the source database unchanged.

```sh
python3 tools/offline-memory-extract/extract.py \
  /backup/project/.opensymphony/memory/memory.duckdb \
  /private/recovery/project-v3 \
  --repository github:team/project --code-repo-id project

# Run the following in the destination project using the v4 binary.
opensymphony memory migrate preflight /private/recovery/project-v3
opensymphony memory migrate import /private/recovery/project-v3
opensymphony memory migrate verify /private/recovery/project-v3
opensymphony memory migrate activate /private/recovery/project-v3
opensymphony memory status
```

Preflight validates file digests, inventory counts, owner identity, path
containment and file membership. A manifest checksum identifies the staging
file. Digests detect corruption. They provide no proof of authorship. Use a
trusted archive. Import commits at most 32 captures per transaction and one
snapshot per transaction. Repeat import with the same archive after an
interruption. Verification compares active capture payloads and archive flags,
dependency pairs, PR payloads by owner, and each recovered snapshot's file
versions. Activation repeats the checks and uses a non-overwriting hard link
beside the staged checkpoint. A failed link leaves the target untouched.
If the graph is already present, stop and inspect the destination.

The archive retains the original tables. For several repositories, extract
each owner from its own checkpoint, then run
`python3 tools/offline-memory-extract/combine.py /private/recovery/all /private/recovery/a /private/recovery/b`.
This produces a single archive with a source inventory and separately checked
originals. Run the same four migration commands against the combined archive.
Each owner maps to one repository. A parent can cite additional repositories
through a terminal envelope with matching scopes, run ID and full commit ID.
When the destination has a repository inventory, it must include all of
those repositories. An archive with code snapshots and zero captured issues
uses the same migration commands. Shared issue keys require matching
titles, visibility and capsule bodies. Conflicting sources stop the import.
A central catalog missing owner-specific provenance needs the source checkpoints.

The importer reconstructs
completed code snapshots from matching path, digest, parser and query-pack
versions. A missing fact becomes an explicit skip. Reindex the destination
against its target revision to refresh derived analysis and sizes. Raw source
registration records, older sync receipts, partial staging tables and
unattached facts remain in the archive. Review those separately before
retiring v3. Keep Markdown alongside the graph for editing, docs sync and OKF.

Before new work begins, rollback means restoring the frozen v3 executable
and backup together. After accepting v4 writes, stop the writer, preserve
the complete new instance and reconcile those changes before any rollback.
An OKF export alone does not contain all review and code history.

## Recover a v4 checkpoint

Stop the memory server. Back up configuration, Markdown, source repositories
and the graph together. Use a private directory outside the active instance.

```sh
opensymphony memory checkpoint backup /private/recovery/v4
opensymphony memory checkpoint verify /private/recovery/v4
# In an initialized copy with a new graph destination
opensymphony memory checkpoint restore /private/recovery/v4
```

Compare the returned SHA-256 and generation with the receipt kept at backup
time. Restore refuses an existing graph or recovery log. Keep the original
and restored projects separate until reconciling writes made after backup.

## Refresh an existing graph and its Markdown

Work in the owning checkout with the memory service stopped. Back up the graph,
the memory directory, the repository configuration and the documentation.
Run the first pass on a private copy. Keep its Git origin and committed
history so local evidence can be checked against the original repository.

### Regenerate issue capsules

```sh
opensymphony memory regenerate-capsules --all --dry-run
opensymphony memory regenerate-capsules --all
opensymphony memory regenerate-capsules --issue APP-42,PR-17 --dry-run
```

Regeneration reads active captures, including archived issues. It rebuilds
missing generated Markdown, projects repository evidence, and reconciles
the frontmatter sync state against the graph. It preserves the original
capture narrative, handoffs, and notes outside the managed section. It
does not contact a tracker or create a new capture revision. An edited
managed block, ambiguous owner or mismatched identity stops the batch.
Preserve any edits as manual notes and reconcile the file before retrying.

### Recapture historical evidence

```sh
opensymphony memory recapture --all --include-archived --dry-run
opensymphony memory recapture --all --include-archived --batch 20
opensymphony memory recapture --all --include-archived --batch 20 --after APP-42
opensymphony memory recapture --issue APP-42 --include-archived --github --dry-run
```

Use the returned `next_after` key for the next page. Selection is lexical.
Both maintenance commands accept either `--all` or a comma-separated
`--issue` list. The JSON report gives the selected and archived counts,
per-file line changes, revised keys, and evidence gaps. Repeating the same
input repairs interrupted writes. A graph transaction commits one issue
at a time. Earlier issues can remain committed if a later write fails.

Recapture matches the GitHub origin against the repository ID, which defaults
to `github:OWNER/REPO`. Use `--repository` for an explicit graph ID. The
default pass checks recorded merge revisions against local Git. Use
`--include-archived` to select archived captures. For each selected Linear
issue, `--linear` reads both active and archived PR attachments, including
links created through OAuth clients. Add `--github` to verify merge identities
or search for an unlinked issue key. These options contact providers even
during a preview. PR-only capsules skip Linear. Neither option writes to
the tracker. A link to a different repository stays separate from local PRs.

A changed observation creates a new active revision under the original
source and preserves its archive flag. The prior revision remains available
through `memory history`. Resolve accepted
or disputed guidance before replacing its source. Recapture operates on
existing records. Use `memory capture` for new tracker issues or
`memory import` for a reviewed evidence file. Use `memory seed` to
propose lessons for review, a separate decision from recapturing evidence.

### Review recapture exceptions

Read `gaps` for findings that need investigation. A closed PR may have a
merged replacement, or the work may have landed before the issue was opened.
Check the tracker, PR state and Git history. Never assign a replacement's
merge commit to the closed PR.

1. Apply any verified evidence revisions first. In the private issue capsule,
   add one `## Historical evidence review` section after the managed block.
   Record the explanation and links to the evidence. Regeneration preserves
   this section. A note alone leaves every finding open.
2. Preview the issue. The `review_candidates` map pairs each eligible finding
   with a token. Check the exact PR URL or the missing-link finding against
   the note. When a PR lacks a recorded merge commit, check it with
   `--github` first. A merged PR can then supply evidence for recapture.
3. Record only the findings you verified. Use the same lookup flags as the
   preview. Repeat `--record-review` for additional tokens. You can add
   `--dry-run` to inspect the proposed Markdown change first.

```sh
opensymphony memory recapture --issue APP-42 --include-archived --linear --github --dry-run
opensymphony memory recapture --issue APP-42 --include-archived --linear --github --record-review "$TOKEN"
opensymphony memory recapture --all --include-archived --dry-run
```

The CLI writes a review marker in the manual part of the capsule. It
binds the finding to the repository, owner, issue, active capture and review
text. Keep the private Markdown with the graph backup. To withdraw a decision,
remove its marker. Changed notes or capture revisions require fresh review.
The CLI rejects stale tokens and `--all` with `--record-review` before writing.

Matching findings appear under `reviewed_exceptions` with their original
diagnostics. New findings on the same issue stay in `gaps`. Provider failures,
open PRs observed on GitHub, conflicting identities and missing Git objects
remain actionable. A local-only scan checks only locally recorded links.

### Regenerate topic documentation

```sh
opensymphony memory sync-docs --dry-run
opensymphony memory sync-docs
opensymphony memory lint --public-docs
git diff -- docs
```

An unfiltered sync rebuilds every eligible topic, including topics already
marked synced. Use `--since-last-sync` only for pending captures. A partial
area sync leaves an issue pending if another stable area still needs coverage.
The graph and generated local capsule frontmatter record the resulting state.
Rerun after any interrupted projection and check the status before archiving.

For reviewed public documentation, keep `memory-topics.yaml` beneath the
configured public docs root. Each entry uses a configured area slug. Review
these inputs as public copy. The renderer links the source and up to three
merged PRs from the topic that match both the specified repository URL and
the exact changed path. Private issue titles, workpad text, and pending
lessons stay out of this section. A citation records an edit to the file.
Verify the stated behavior against the current source.

```yaml
repository: owner/project
topics:
  parser:
    source: src/parser.rs
    decision: Keep incomplete syntax trees available for diagnostics.
    check: Parse a fixture containing an unterminated expression.
    caution: A partial tree may omit declarations.
```

### Refresh the Code Graph

```sh
git fetch origin develop
opensymphony memory index-code --repository github:owner/project --branch develop --dry-run
opensymphony memory index-code --repository github:owner/project --branch develop
```

The target is the remote-tracking branch when available, otherwise the local
branch. Compare `head_revision` with the intended commit. The default file
budget is 2,000. An explicit `code_intel.ast.max_files_per_request` setting
takes precedence. For a single offline run, `--max-files` accepts 1 through
10,000. Inspect skipped paths and parser diagnostics even on a completed run.


## Capture guidance during work

Before planning, read direct predecessors. Check the source against the
working revision, then record which plan step or test changes. Refresh context
after scope changes, on resume and during review. Record a decision or warning
when it becomes useful, update the evidence as tests change and remove advice
invalidated by review.

Use one section in the active workpad. In the merged PR description keep only
findings that can be verified from shareable repository evidence. Do not
paste tracker comments, local paths, logs, personal data or credentials.
Check the draft before posting with `opensymphony memory lint --pr-body < draft.md`.
This reads up to 512 KiB locally before resolving a remote memory endpoint.
It checks the capture format, known credential patterns, private memory links,
workpad headers and tracker links in handoffs. It never prints the draft.
Review for confidential information the patterns cannot identify. Private
source records and snapshots can still contain sensitive original evidence.
The workpad and merged PRs together contribute up to three distinct entries.

```md
### Engineering handoff
#### Parser diagnostics
- Applies when: a Rust file falls back to text analysis.
- Finding: The caller needs the original parser diagnostic.
- Why: Without it an empty symbol set looks like a successful parse.
- Next check: exercise an unsupported file and inspect the provider trace.
- Evidence: the fallback trace test and the PR that changed the provider.
```

Replace the example evidence with a real citation. Leave routine work empty.
Use a title and single-line bullets exactly as shown. Omit `Why` if unknown.
Keep each entry within 120 words and 1,500 UTF-8 bytes including formatting.
For historical extraction use plain text without angle brackets, a finding
of at least 12 characters and at least five characters for each other field.
Keep each field within 560 bytes. The parser skips HTML comments and fenced
examples and rejects incomplete or sensitive entries before summarization. It stores the author's note separately from reviewed
guidance. Search and briefs use the compact capsule. Context prefers explicit
includes and blocking predecessors, omits the current issue and adds at most
800 UTF-8 bytes of reviewed guidance across the selected briefs. A saved
predecessor edge can supply the relationship when the live issue is absent.

## Review on the local desktop

Configure the same private `OPENSYMPHONY_MEMORY_ADMIN_TOKEN` in the gateway
and native desktop process. Use a random value of at least 24 characters.
The desktop accepts only `http://127.0.0.1:2468` by default. If necessary,
set `OPENSYMPHONY_GRAPH_ADMIN_URL` to the exact IPv4 loopback gateway URL.
The native command refuses other profiles and disables redirects and proxies.
The token stays in the native process. Leave it unset to disable this route.

In the Knowledge Graph reader select **Recover and review memory**. Preview
the repository, check the issue count, then start a ten-issue batch. Optional
GitHub retrieval requires explicit selection. The desktop uses local
extraction. Model profiles and Linear enrichment run through the CLI.
Pause or cancel an active desktop job to stop provider requests. A stop
cannot retract a request already received by a provider. A job that loses
its client remains visible on refresh. A pending proposal includes its
quoted support and surrounding excerpt for manual review.

## Recover knowledge from archived work

Stop the instance and run these local maintenance commands from the destination
checkout. Use the exact repository ID stored at capture or migration.
For a central instance that might be `github:repository:42` or
`github:repository:team/project`. Supply the same central configuration
for a numeric ID so the tool can resolve the GitHub locator and checkout.
Preview shows the resolved `github_locator`. Confirm it matches the
expected project before starting the job. The CLI emits JSON.

```sh
opensymphony memory seed preview --repository github:team/project
opensymphony memory seed run --repository github:team/project --batch 10
opensymphony memory seed status --job "$JOB"
opensymphony memory seed resume --job "$JOB" --batch 10
opensymphony memory review list APP-123
opensymphony memory review accept "$REVISION"
opensymphony memory brief APP-123
opensymphony memory history APP-123 --as-of 2026-12-01T00:00:00Z
```

Use the returned job ID for `JOB` and a proposal's revision ID for `REVISION`.
Repeat `--issue APP-123` to limit a preview or a run. A batch processes 1–100
captures. Each incomplete batch pauses. `pause` and `cancel` act between
batches under the offline writer lock. Cancellation preserves prior decisions.
Resume with the same profile and GitHub setting. Status includes unavailable
PRs, mismatched repositories, missing commits and model failures.

After a failed lookup, use `opensymphony memory seed retry --job "$JOB"`
with the original provider flags and profile. This rechecks captures with
gaps in a completed job. Use `resume` if the retry pauses at the batch
limit. Existing claims, decisions, usage and reservations remain intact.
A recovered PR can use remaining budget. Changed evidence for a PR that
already has a receipt goes through local rules without another model call.
The local review panel exposes Retry for eligible local jobs.

For an archived issue with saved PR links, run `opensymphony memory seed run
--repository github:team/project --issue APP-123 --github` without Linear.
A structured handoff with a merge commit supplies the situation, finding,
reason and next check. Review the cited test or revision in the excerpt.
The seed creates a pending proposal. Inspect it before accepting. Verify the
result with `opensymphony memory context --issue APP-124 --include APP-123`.
A historical proposal and the original author handoff have separate lifecycles.

The default pass reads stored PR summaries and, when the checkout's origin
matches, local merge messages. It needs no Linear session
and never changes issue state. `--linear` uses the configured Linear
client to look up historical attachments by identifier, including archived
issues. The issue and project must match. Access failure leaves saved links
and GitHub discovery available. Combine with `--github` to inspect the PRs.
`--github` enables read-only GitHub CLI
enrichment for linked PRs, or bounded discovery by issue key when links are
missing. Discovery checks exact issue mentions. At most eight PRs per issue
are processed. A PR number is meaningful only in the requested repository.
A conflicting merge SHA is a gap. The review panel separates reported checks, changed tests and reviewer text from the author excerpt. Treat review text and agent output as
untrusted evidence. Inspect the quote, its surrounding context, the actual
merge, test results and the current implementation before accepting guidance.

Use `review reject ID` for an unsupported proposal, `review retire ID` for an
obsolete accepted statement and `review accept NEW --replaces OLD` for an
explicit replacement of the same claim. `review dispute ID` immediately removes guidance from default context and
the graph. Use `review resolve ID` to reinstate it or retire the disputed
claim. Accept with `--expires RFC3339` to limit its validity. Expired guidance
requires `review renew ID --expires RFC3339` after checking applicability.
Replacement must match owner, repository, issue and statement kind.
History uses observation times,
so recovering an old PR today cannot add advice to yesterday's view.
Private reviewed guidance appears in current authorized briefs, search,
private topic sync and the full-access graph. Withdrawal removes source-backed
guidance from current reads. Public projections omit these private revisions.

### Optional model extraction

Only supply `--profile /private/seed.json` with approval to send selected
material to that endpoint and a budget. The file contains a credential name.
Keep its value in the environment. A model call can send private PR text,
author statements and commit messages. The local pattern filter cannot
guarantee complete redaction. A loopback fixture profile looks like this.

```json
{
  "endpoint": "http://127.0.0.1:9800/v1/chat/completions",
  "model": "fixture",
  "key_env": "OPENSYMPHONY_SEED_KEY",
  "input_micros_per_million": 1000000,
  "output_micros_per_million": 1000000,
  "max_input_tokens": 2000,
  "max_output_tokens": 500,
  "budget_micros": 5000,
  "max_requests": 2
}
```

Use the provider's actual prices in millionths of a dollar per million
tokens. Preview reserves nothing. Before each request the worker persists a
maximum reservation rounded up to a whole microdollar. It retains that
reservation on failure or ambiguous shutdown. Resume skips recorded requests.
Status includes `reserved_micros`, `accounted_micros` and a per-request
`usage` map of provider token counts, calculated prices and safe request
identifiers. An unavailable or malformed response retains its full reservation
without adding estimated charges. Configure `timeout_seconds` from 1 to 120,
default 45. The ledger accounts for reservations at configured rates. It cannot enforce
provider billing, tokenization or surcharges. The endpoint must return a JSON
object and token usage. Invalid quotes, unsupported rationale and unbounded
responses fail validation. Every accepted model output starts pending review.

## Investigate a change

Open a completed task's capsule. Inspect its reviewed guidance, dependency
links and evidence. Follow an indexed file to Code Graph. Open a symbol's
neighborhood and use the issue or memory links to return. The investigation
arrows restore the earlier view. Choose **Trace connections from here** and
select another record to inspect the bounded path, direction and confidence.
Search highlights matching records in the
current view. Timeline highlights dated records through the selected UTC day.
Use `memory history` for proposal and review events. The map date filter does
not reconstruct a historical scheduler snapshot.

### Predecessor changes

Worker context records a digest of each visible predecessor brief. A missing
capture is marked unavailable. OpenHands refreshes the managed artifact on
every attempt. Continuations identify changed dependencies and withdrawals
within an 800-byte notice. A failed refresh invalidates prior guidance.
Codex and ACP workers receive the same scoped recheck directive for the
first edit and for resumed work. The scheduler never waits for a capture.

### Topic feedback

Use `memory review useful REVISION` to record a usage signal or
`memory review outdated REVISION` to withhold the claim until resolution.
Both actions appear in the local review panel. Feedback is private and
carries an observation time. Reviewing a claim marks the capsule for
documentation sync. Selecting an issue for sync rebuilds the affected
topics from all active contributors. Private capsules supply only their
issue identifier and leading PR number to public summaries. Private
topics can include current accepted guidance.

### Investigate as of a date

`opensymphony memory history TEAM-17 --as-of 2026-12-01T23:59:59Z`
returns observations in chronological order. With local administration
configured, choose **Trace project history** on a task, memory concept or
code file. The file lookup follows the repository and path together. The
reader shows up to 12 tasks and the latest 80 observations for each. Choose
a cutoff and a comparison date to mark newer events. A recorded symbol
lists the observed revision. Opening a link takes you to the current graph.

Dispatch history observes published control-plane transitions. A gap in
the subscriber stream triggers a warning and a fresh comparison on the
next snapshot. An observation can postdate the underlying merge, activity
or symbol snapshot. A changed test file identifies an investigation target.
It supplies no execution result.

## Release qualification

Run `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test`, `npm run type-check` and `npm test -- --runInBand`. The local
CLI fixture `python3 tools/offline-memory-extract/test_seed.py` uses a mock
HTTP endpoint, an archived issue, a failure response and a bounded budget.
The [workbench](graph-view.md#graph-visualization-workbench) covers native
painting and `?fixtures&nohic`. Supply `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH`
to run the browser test against an installed compatible browser.

Before distribution, qualify clean installation and signed bundles for each
platform, restore after interrupted activation, test constrained disks and
large concurrent workloads, and run the [held-out memory evaluation](specs/semantic-project-memory.md#how-to-prove-that-the-change-helps).
Measure release size, startup and memory against v3. Keep reviewed knowledge
quality separate from proposal counts.

Build the release CLI and desktop binary. Run
`scripts/validation/graph-release.sh CLI DESKTOP` for an isolated version,
dependency, packaging, cache installation and reopen check. It signs
temporary macOS copies ad hoc. Set `REQUIRE_DISTRIBUTION_SIGNATURE=1`
to require a Developer ID signature and a successful Gatekeeper assessment
on the supplied macOS artifacts. Local installation never starts the UI.
Measure identical CLI operations with
`python3 scripts/validation/graph-footprint.py V3_CLI V4_CLI`.
