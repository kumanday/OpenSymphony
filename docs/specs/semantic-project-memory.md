# Project memory that carries engineering decisions forward

**Design proposal · 12 December 2026**

The [LadybugDB reference architecture](ladybug-memory-architecture.md) defines
the backend for the next major release. The implementation review covers the
[v3 memory pipeline](https://github.com/kumanday/OpenSymphony/tree/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src).
The behaviors and thresholds below are proposed. The [memory guide](../memory.md)
describes the shipped commands.

A developer changing the code intelligence provider needs to know which errors
can be recovered, which must stop the request, and where those boundaries are
tested. A later architect needs to know why the provider sits outside the
memory module and what would justify changing that decision. A list of pull
requests makes both people reconstruct the answer.

Keep the issue capsule as a record of the work. Add a short handoff for the next
consumer and maintain durable knowledge by subject across issues. Start by
carrying one useful finding all the way from an existing workpad to a dependent
task. Use the same evidence to decide whether the finding should outlive that
task.

## One change, two useful answers

### For the next task

A developer moving the provider interface after [PR 167](https://github.com/kumanday/OpenSymphony/pull/167)
should receive this before making a plan.

> **Keep two error paths separate when moving the provider.** If a requested
> Rust file is missing or contains invalid UTF-8, return the repository summary
> and a trace explaining why AST analysis failed. If a symlink resolves outside
> the repository, reject the request. A catch-all fallback would hide the
> containment error. Check the missing-file, invalid-UTF-8 and Unix symlink
> cases in the [predecessor's tests](https://github.com/kumanday/OpenSymphony/blob/b025513436510ce121fe91075b8649278107c564/crates/opensymphony-code-intel/src/lib.rs#L959-L1010).

The test assertions establish expected behavior. The catch-all warning is a
deduction from those assertions. A review comment alone would establish only
that someone raised the concern.

### For a later design review

After [PR 179](https://github.com/kumanday/OpenSymphony/pull/179), a new provider author
should find this under **Code intelligence → Provider ownership**.

> **Put provider types in code intelligence.** The memory adapter preserves
> `CodeIntelIndex` for existing callers and translates provider errors there.
> A new provider can implement `CodeIntelProvider` without importing memory
> internals. Test the provider's fallback behavior separately from conversion
> of scope and source references at the adapter. Revisit the adapter when
> callers can migrate off the legacy interface.

The [documented boundary](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/docs/code-intelligence.md#L32-L41)
and [adapter test](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/lib.rs#L1258-L1290)
support the architecture and conversion claims. The suggested migration
trigger is advice. The [v3 fallback tests](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-code-intel/src/lib.rs#L2999-L3050)
still specify the three errors. The refactor changes ownership while the
behavioral constraint survives. Keep those claims independently revisable.

## What has to change

| Existing behavior | Design consequence |
| --- | --- |
| The [workflow](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/WORKFLOW.md#L378-L392) asks for a commit and validation summary. The [workpad](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/WORKFLOW.md#L589-L620) starts with environment, plan and checklists. | Ask for the lesson while the author still remembers why a choice mattered. Keep the existing workpad and record evidence as it appears. |
| [Capture](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/capture_render.rs#L896-L958) flattens and truncates comments and PR bodies. The [comment filter](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/util.rs#L230-L256) excludes comments of 400 words or more from decisions. [Risks](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/capture_render.rs#L1075-L1090) depend on keyword matches. | Parse a bounded section before prose truncation. Treat missing evidence as unknown. Preserve transcript and secret exclusion. |
| The [context selector](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/query.rs#L635-L785) already recognizes blockers. The [brief](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/util.rs#L262-L289) omits review and rework. | Carry the resolved finding, why it matters, and its test through the existing selector. Keep raw review threads available by reference. |
| [Topic generation](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/index.rs#L5946-L6044) takes up to six outcome lines, searches for the word “invariant” and uses capture warnings as gotchas. | Derive each topic from the full set of applicable, accepted claims. Keep ingestion diagnostics on the operator surface. |

### Smallest worthwhile change

Use the following directive in the workflow template, workpad instructions and
memory skill. A worker records observations in the workpad. The capture service
owns memory writes. The same format can travel in an authorized PR description
for work done outside the orchestrator.

> Update **Engineering handoff** when a test changes your understanding, a
> review changes the implementation, or you choose between meaningful options.
> Before handoff, retain at most three things that could change another
> developer's plan. For each, say when it applies, what you found or chose,
> why it matters, and what to do or verify. Cite a specific test, diff, design
> note or reproducible observation. Distinguish measured facts, stated
> rationale, your recommendations and unresolved questions. Include a rejected
> approach only when you have evidence for its result. Remove guidance
> invalidated by rework. Leave the section empty for routine work with no
> transferable finding.

At kickoff, pair it with a consumption rule.

> Read the handoff for your direct dependencies before planning. Check each
> relevant constraint against your checkout. When it changes your approach,
> mention the affected plan step or test once in the workpad. When evidence
> disagrees, record the conflicting reference. Refresh after discovering the
> affected code or receiving a newer predecessor revision.

Use a single `### Engineering handoff` section in the existing workpad. Under it
each entry has a short heading and up to five labeled bullets. Require
`Applies when`, `Finding`, `Next check` and `Evidence`. Allow `Why` when recorded.
A prefix on the finding distinguishes an observation, decision, warning,
recommendation or question. Accept ordinary Markdown. An empty section means
the author found nothing worth transferring. An absent section means
unassessed. A malformed entry gets a diagnostic and stays available as source
evidence. Leave unsupported claims out of the handoff.

A complete entry for the provider example would read as follows.

```md
### Engineering handoff

#### Error handling in the composite provider
- **Applies when** changing how the provider handles a requested Rust file.
- **Finding** [observation] Missing and non-UTF-8 inputs fall back with a trace. A symlink outside the repository raises a containment error on Unix.
- **Next check** Exercise all three cases after changing error conversion. Check the trace as well as the summary.
- **Evidence** crates/opensymphony-code-intel/src/lib.rs at b025513436510ce121fe91075b8649278107c564, lines 959–1010.
```

Here the tests establish the behavior. The entry leaves the optional reason
blank because these assertions do not record the author's motivation.

Read the section from the bounded source before the 400-word filter. Enforce
the same privacy exclusions on extracted material and reject transcript-like
content. Stop at the next heading of equal or higher rank outside a code fence.
Cap each entry at 120 words and report overflow. Preserve citation targets
intact or flag the entry. Test the section at the end of a long workpad, with
Unicode, repeated edits, malformed headings and a review that reverses a choice.

A prompt-only trial can put the most important sentence first in the PR summary.
It tests whether authors can produce useful guidance. The extractor, storage
and retrieval changes are required for reliable delivery.

## Delivering the handoff

1. **Preserve evidence.** Extend the current terminal capture path to read the
   structured notes, tracker links, review dispositions, checks and verified
   repository revisions. Record the origin of every item. Separate a PR that
   implements the issue from one that mentions it. Treat merge status,
   association with this issue and evidence for a particular claim as three
   independent questions. A green aggregate check cannot establish which
   regression test ran.
2. **Resolve before summarizing.** Compare a finding with the final diff,
   test assertions and cited run result where available. Distinguish a fix
   present in the code, a test present in the tree and a test observed passing
   on that revision. Preserve unresolved concerns as questions. A canceled
   experiment may yield a bounded negative result. It cannot establish shipped
   behavior. Record the inputs, failed alternative, observed consequence and
   conditions under which a retry might be justified.
3. **Publish the short version with capture.** Put a private, versioned handoff
   alongside the generated capsule content and index it in the same capture
   generation. Show the useful entries first in `brief` and `memory.context`.
   A cited observation can reach an authorized direct consumer immediately,
   labeled with its source and revision. An unchecked suggestion stays
   advisory. Model calls and topic regeneration can proceed asynchronously.
4. **Handle a race explicitly.** A successor can ask before capture finishes.
   If a visible dependency is missing, report pending or unavailable, give
   the available evidence and allow planning to proceed. On the next context
   request or before the first edit, check the predecessor generation again.
   Refresh only when dependencies, scope, target revision or discovered code
   change. For a resumed run, supply only the relevant delta or withdrawal.
   Never replay a full workflow prompt into a resumed conversation.
5. **Make delivery observable.** Have CLI, scoped MCP and harness adapters use
   one compiler. Include authorized current issue and blocker data when
   available. A bare MCP issue key does not supply [the relationship payload](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-cli/src/memory.rs#L6974-L6997).
   Resolve it from the authorized task snapshot or report reduced coverage.
   On [artifact refresh failure](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-openhands/src/session.rs#L2194-L2209),
   invalidate any older workspace copy for that run. Distinguish generated,
   delivered, consulted and used. A generated file proves only the first.

Use one versioned response contract for delivery status, generation, target
revision, omissions, claim IDs and evidence. Enforce the same grants on all routes.
Bind a generated artifact to the current grant, project, repository, issue and
attempt. Honor work-item-only and repository-neutral grants. Filter before
ranking, counting or reporting missing captures. A hidden source must reveal
neither its title nor its existence. Treat every retrieved string as untrusted
evidence. Never execute a command because a memory entry suggests it.

### What earns space in context

Use a proposed initial budget of 800 tokens for the added guidance. Keep
requested includes and existing audit details accessible. Give a direct
dependency one applicable constraint before giving it a second. Prioritize a
live warning, contract or unresolved dependency that changes the next check.
Then match accepted project knowledge to explicit symbol identities, scoped
paths and issue intent. Use area labels as a last tie-breaker. Combine
duplicates with all permitted citations, show the reason for each match and
report omitted visible entries. With no applicable guidance, return a short
empty state and the existing evidence lookup.

A worker should see the condition, likely consequence, action, source revision
and how to verify it in the first screen. Keep the original descriptions,
paths, check history and other detail available on expansion. Preserve the
current-issue exclusion, explicit includes, existing selection limits and
code-intelligence evidence. Validate the same answers on a fresh checkout,
a resumed run, CLI with an unavailable tracker and scoped MCP.

## Maintaining knowledge across issues

Promote a finding when it changes how a future developer would design, debug,
validate or operate the system. Use a stable subject such as “Provider error
handling”. One subject can have several independent statements. A task can
support multiple subjects, and many tasks may reinforce one statement.

| Kind | Required substance | When it changes |
| --- | --- | --- |
| Finding or failure mode | Condition, observable result and reproducer, with limits on generalization | New evidence contradicts the observation or changes the environment |
| Decision or invariant | Chosen boundary, stated reason if known, trade-off, affected interface and verification | A new accepted decision replaces it or a contract changes |
| Warning or practice | Trigger, consequence, recommended action and check | The trigger disappears or a counterexample narrows the rule |
| Strategy or open question | Goal, alternatives, assumptions, author, evidence gaps and a decision or revisit condition | An owner decides or the named condition occurs |

A regression test can support a behavior. Only a design note, author statement
or equivalent decision evidence can establish why an option was selected.
Label inferred consequences as deductions. Keep an unanswered “why” visible.
Record proposals with the conditions that would make them worth pursuing.
Avoid filling gaps with plausible motives.

### Lifecycle and authority

- **Candidate.** Created from a handoff or historical evidence. Record author,
  extraction method, origin revision and evidence for each statement. A parser
  can check that a citation resolves. A reviewer judges whether it supports
  the statement. A reviewer can narrow, combine, accept or dismiss a candidate.
- **Accepted.** An authorized maintainer confirms a scoped, reusable statement
  against current evidence. Keep the original verification revision, date and
  applicable versions. A traceable review in the existing PR process can count
  as that confirmation when it explicitly covers the statement. Merge alone
  grants no such approval.
- **Needs review.** A relevant contract, linked test, symbol, supported version
  or source permission changes. Use reverse references to find affected
  statements. Suppress unverified guidance from the default recommendations.
  A renamed path triggers re-resolution. Investigate a failing test before
  drawing conclusions about the design.
- **Disputed or superseded.** If two statements disagree, first check whether
  they describe different versions or scopes. For overlapping scopes retain
  the conflict and surface the question with both visible sources. An explicit
  resolution can narrow a statement, retire it or accept a replacement that
  links to the old version. Retain history for as-of queries.

Track capture integrity, evidence sufficiency and current applicability
separately. The [capture hash](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/capture_render.rs#L519-L524)
covers the issue and matched PR inputs. A change elsewhere can invalidate a
claim while that hash stays identical. Store verification against a repository
revision and dependency fingerprints. Recheck on affected changes and on
retrieval when coverage is uncertain. Never mark an old test as passed today.

### Roles for language models

Ask the working agent to record the experiment and its result while the
evidence is available. Evaluate a separate extraction job for historical issues,
unresolved review outcomes and comparisons across tasks. Give it a bounded,
authorized set of final diffs, tests, review resolutions, handoff entries and
existing decisions about the subject. Ask it to return candidate statements
with exact evidence, a competing explanation, missing information and a
proposed relation to current knowledge where available. Allow zero output.

Validate source locators, revisions, scope and visibility independently. Cache
by source fingerprints, subject version and extractor version. Run outside
the memory writer lock with bounded retries and an explicit cost budget. The
writer rechecks the evidence generation before publishing. A stale result
is discarded. Failure leaves the capsule and immediate handoff usable.
Model access to private sources requires an approved data route. Store concise
reasons and observations, never private reasoning traces or full transcripts.
Evaluate extraction quality separately from retrieval quality.

## Storage, graph and topic contracts

### Graph query engine

LadybugDB is the sole database for semantic memory, task history and code
intelligence. The [reference architecture](ladybug-memory-architecture.md)
defines the native graph, query patterns, persistence, ownership and release
checks. Build and test that architecture from the first working slice.

Commit the capture, handoff, evidence and typed relationships together. Keep
the reviewed claim separate from the work item that first reported it.
A claim can collect support from several tasks and a task can change several
claims. Follow the exact revision used by a consumer when explaining a past
decision. Show the current authorized revision when planning new work.

Export a private handoff under `opensymphony.handoff` in its issue capsule
and publish each independently revisable statement as a `knowledge-claim`
concept, such as `knowledge/code-intelligence/provider-fallback.md`. The
[OKF contract](okf-memory-spec.md) preserves readable citations, typed
relationships, revision metadata and unknown extensions. A complete private
recovery set also retains the supporting history and source inventory.

Graph operations return the permitted path steps and evidence, source
revisions, coverage, truncation and generation. The agent's guidance,
knowledge reader and code inspector must agree on why a result was selected.
The graph service owns the Cypher. The orchestrator owns scheduling and
dependencies that control dispatch.

### What a graph edge means

| Question | Directed relation | Evidence required |
| --- | --- | --- |
| What unblocked this work? | Task `depends_on` earlier task | Tracker relationship |
| What did the work establish? | Claim `supported_by` evidence | Source locator with a matched revision |
| Where does it apply? | Claim `applies_to` contract or symbol | Checked scope and resolved code identity |
| How is it tested? | Claim `specified_by` regression test | Assertion at a known revision. A run result is separate. |
| What changed our minds? | New claim `supersedes` old claim, or claim `contradicts` another claim | Explicit replacement decision or cited conflicting evidence |
| Did the guidance matter? | Consumer `applied` claim | Workpad, plan, diff or test identifying the use |

Keep tag, topic, same-file and same-milestone matches as discovery hints.
A common subject cannot prove causation. Use curated labels and independent
evidence for topic assignment. Prevent an inferred milestone match from
teaching the same mapping back into configuration. Distinguish primary topic,
optional secondary topics and low-confidence suggestions. Leave genuinely
unclassified items unassigned.

Normalize the existing task links and evidence at capture. [Live indexing](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/index.rs#L246-L276)
currently initializes links and citations as empty while [OKF reindexing](https://github.com/kumanday/OpenSymphony/blob/eec821a867b8ddabbcc806da695cb0cc2c519517/crates/opensymphony-memory/src/index.rs#L5632-L5656)
reads them from concepts. Keep source references distinct from citations.
Qualify PR identifiers by repository and local citation numbers by owning
document. Preserve multiple predicates between the same endpoints. Revoke
derived claims and relationships when their support becomes inaccessible,
unless an independently authorized version has sufficient evidence.

In the [Knowledge Graph](llm-wiki-graph-view-spec.md), open a subject on its
current decisions, warnings and open questions. Show “Why this applies” and
“Last checked” before source metadata. Expand to work history on request.
A developer can start on a task, follow the predecessor to the handoff, open
a claim, then jump to the [Code Graph](code-graph-view-spec.md) at the tested
symbol and revision. The reverse journey shows why that symbol matters.
Unresolved targets stay unresolved. The [shared engine](graph-visualization-engine.md)
displays typed relationships supplied by the gateway. Release the versioned
contract with its clients. Report incompatible schemas explicitly.

For topic docs, use changed issues only to select affected topics. Recompute
each managed section from **all active accepted claims** in its visibility
scope. Keep an independent chronological history. Preserve hand-written
material. Omit unsupported sections. A lack of recorded warnings says
nothing about the presence of defects. Public sync requires independently
public evidence, explicit publication eligibility and redaction checks.
Private findings stay private even if their links are removed.

## How to prove that the change helps

Run the LadybugDB release candidate on an isolated instance. Start with one
dependency chain and one subsystem. Compare with frozen historical outputs
at the same parent revision using equal context and model budgets.
Include tasks with no useful predecessor, a rollback, a failed approach,
a cross-repository reference and a routine change with no new lesson.

| Comparison | What it tests |
| --- | --- |
| Frozen historical brief vs. handoff directive alone | Can workers express useful lessons and does current capture retain them? |
| Same authored inputs through section parsing and targeted delivery | Does the right consumer see the actionable distinction before editing? |
| Add accepted subject knowledge for tasks without explicit links | Can a later maintainer recover the rationale, exception and current test? |
| Add optional model extraction on the same sources | Does it recover additional correct lessons worth its cost and review time? |

Build the expected answers independently. Use only evidence available before
the consumer started. Exclude later reviews, regenerated capsules, future
graph links and downstream fixes from the inputs. Treat a reconstruction from
subsequent evidence as an illustration only. Hold out whole dependency chains
to avoid scoring paraphrases of the examples. Have a reviewer blind to variant
score correct action, rationale, relevant exception, verification, noise and
unsupported assertions. Record tokens, latency, cost, correction effort and
repeated review failures. Treat clicks and retrieval counts as diagnostics.

**Proposed pilot gates.** Use 20 held-out dependency cases with a known
transferable constraint and 10 later architecture questions. Aim for at least
16 of 20 correct constraints in the first three entries and 8 of 10 correct
current answers with a supporting locator. Require improvement over both
baselines on the paired tasks before expanding. Report counts and individual
failures. Measure production impact separately after the pilot.

**Correctness gates.** Every cited target in accepted guidance must resolve
within scope. Test zero unauthorized disclosure, invented justifications,
silently stale advice and false claims of passing checks on the test set.
Include two repositories with the same PR number, two claims from one issue,
a changed review, withdrawn access, a renamed symbol, a reopened issue, an
empty handoff and a failed refresh. Confirm incremental and full topic rebuilds
agree, live and imported records yield equivalent edges, and semantic failures
leave normal orchestration intact.

**Recovery of existing memory.** Preserve the original archive. Prioritize
blockers with many consumers, review-driven fixes and repeatedly changed
interfaces. Reconstruct on a private copy from authorized historical sources.
Label reconstruction dates and check applicability against the target revision.
Sample both promoted and rejected candidates before expanding. Record missing
evidence as unknown. Deduplicate repeated references to the same source.
Use the [one-way upgrade procedure](ladybug-memory-architecture.md#one-way-upgrade)
for extraction, verification, activation and release recovery.
