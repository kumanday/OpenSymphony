# Waiting, service tiers and usage limits

An active Linear state means OpenSymphony tracks an issue. It does not mean a
model has work to do. This page covers how the orchestrator decides whether to
start a model-backed run, which Codex service tier the run may use, and how
usage is counted and limited.

## When a run may start

Every launch goes through one check in the scheduler, including continuations
and runs restored after a restart. An issue runs unless one of these holds:

- Its state is listed in `tracker.waiting_states`. The default is
  `Human Review`.
- The last worker reported that it is waiting.
- Three runs in a row changed no commit, file or tracker state. Runs separated
  by a wake time or a bot comment count as in a row, so a worker cannot poll by
  scheduling itself again.
- Ten runs in a row failed or stalled without changing anything.
- Ten runs in a row ended in a workspace OpenSymphony could not compare, for
  example because it holds no Git checkout or takes over 20 seconds to read.
- A configured run or token limit is used up.

The issue is then parked. It stays visible with its reason, keeps its place in
Linear, and holds no worker slot. The wait is saved in the orchestrator state
file, so a restart does not end it.

Repairs started by a parent integration run follow the same limits, but not
waiting states or reported waits. Each repair, and each round of requested
changes, ends any earlier wait and starts the no-progress and failure counts
again. Run and token totals carry over.

After a run ends, OpenSymphony compares the workspace in the background,
including uncommitted work in initialized Git submodules. The
issue's next run waits for the result. An issue's first run waits the same way
until its starting workspace has been read, usually one polling interval. Other
issues are not held up.

OpenSymphony checks parked issues itself through the Linear and GitHub APIs. It
looks at each one at most once a minute, two per 15-second pass, so 20 parked
issues are each checked about every two and a half minutes. If a provider is
unreachable, the issue stays parked. When GitHub reports a rate limit,
OpenSymphony stops observing pull requests with that credential until the limit
resets, for at least a minute and at most an hour. It sends conditional
requests, which GitHub does not count against the limit when nothing has
changed and the request is authenticated. Set `GITHUB_TOKEN` or a review
credential: without one, GitHub allows 60 requests an hour.

Checks run between scheduling steps and are cut off after 10 seconds. After a
timeout, OpenSymphony waits a minute before trying that provider again. A queued run also waits until Linear has
confirmed the issue's current state.

### What ends a wait

| Waiting for | Ends when |
| --- | --- |
| Human feedback | A person comments, reviews or replies inline, a reviewer bot files findings, checks fail, the issue text changes, or the pull request merges or closes |
| Checks, or no progress | Any of the above, or the checks pass |
| Review | Any of the above, a bot comments, or Codex reacts with 👍 |
| External dependency | Same as checks |
| Scheduled time | The time arrives, a person comments, or the issue text changes |
| Repeated failures | A person comments or the issue text changes |
| Used-up limit | The limit is raised |

Moving the issue to another Linear state ends every wait except a used-up
limit, also when it later returns to the same state. Moving it into a waiting
state parks it there.

Each change starts one run. OpenSymphony ignores duplicate deliveries,
workpad edits, a bot rewriting its own comment, and check results that have not
changed.

A failed check counts at once. Further failures while other checks are still
running do not count separately, but the final result does. A check added after
that produces a new final result. Checks pass when
none has failed and none is still running. A check pending for over six hours is
ignored, because GitHub ends its own jobs after six hours. For a queued check
without a start time, the six hours begin when OpenSymphony first sees it, and
begin again after a restart.

### Waits OpenSymphony cannot watch

A wait for checks or a review needs an open GitHub pull request that
OpenSymphony can read. For a local project using a clone hook without a
repository inventory, OpenSymphony reads the target repository's Git
`origin` at startup. It watches only Linear links matching that GitHub.com
owner and repository. It cannot watch a pull request when:

- the issue is a parent issue
- the configured checkout is missing, or a hook-based project lacks a
  single supported GitHub.com origin
- the repository is not on GitHub
- no open pull request of the repository is linked in Linear
- the token may not read the checks or reviews
- the latest commit has no checks, or only checks pending for over six hours

The wait then shows the reason and gets a wake time: 30 minutes at first,
doubling after each recheck that changes nothing, up to four hours. Each recheck
is a model run and counts toward the no-progress limit. If the pull request
becomes readable, the timer is removed.

When GitHub refuses only some requests, everything it did return still counts.
OpenSymphony logs which part was refused.

Comments and issue edits made during a run under the worker's own Linear or
GitHub account are treated as the worker's. If you share that account, comment after the run
ends or move the issue to another state.

OpenSymphony does not watch for merge conflicts. Move the issue or comment on it
when a parked pull request needs a rebase.

### How a worker reports a wait

The orchestrator adds the waiting instructions to every prompt, after the
workflow text, and they override older instructions to poll. The worker writes
`.opensymphony/worker-disposition.json` in its workspace and ends the turn:

```json
{
  "schema_version": 1,
  "status": "waiting",
  "waiting_for": "until",
  "reason": "Review quota resets at midnight UTC",
  "wake_at": "2026-01-02T00:00:00Z"
}
```

`waiting_for` is `human`, `checks`, `review`, `external` or `until`. The file is
read once and deleted, and any file left by an earlier run is deleted before a
new one starts. If `wake_at` has already passed when the run ends, the issue
continues at once. An invalid file is logged and ignored. The no-progress limit
applies in both cases. Once it is reached, OpenSymphony also replaces a reported
`checks`, `review` or `until` wait with the no-progress one.

### Settings

```yaml
tracker:
  active_states: [Todo, In Progress, Human Review, Merging, Rework]
  waiting_states: [Human Review]
agent:
  max_no_progress_continuations: 3
  max_consecutive_failures: 10
```

In a central configuration, `waiting_states` sits beside `active_states` in the
tracker profile and the limits go under `scheduler`. Set `waiting_states: []`
only if workers must run in every active state.

Failures before a turn starts, such as a missing Codex binary, retry with
backoff and do not count toward `max_consecutive_failures`. A launch that fails
after the harness accepted the turn, or that times out, counts as a run because
it may have used tokens. So does one where the reply to the start request is
lost.

OpenSymphony saves each launch before starting the worker. If the save fails,
the worker does not start and OpenSymphony tries again. If the process stops
before the launch result is saved, the next start counts that launch as a failed
run and checks the limits before it resumes the work. A process that keeps
crashing during launch therefore stops at the same limits.

If those limits refuse the work, OpenSymphony asks the OpenHands server to stop
the turn it may still be running. The run stays visible until the server
confirms, and the request is repeated after each stall timeout. Codex and ACP
agents are child processes that end with OpenSymphony.

A run that finishes just before OpenSymphony stops is recorded at the next
start, including the wait it reported.

## Service tiers

Codex saves a service tier in each thread. A new thread takes it from
`~/.codex/config.toml`, and a resumed thread keeps the saved one even after that
file changes. Some models also default to a faster tier when none is requested.

OpenSymphony therefore requests a tier explicitly on every launch,
`thread/start`, `thread/resume` and `turn/start`. The default is Standard:

```yaml
routing:
  harness: codex_app_server
  service_tier: standard
```

`service_tier` accepts `standard`, `fast` or `ultrafast`. Naming a faster tier
here authorizes it for the project. The value must be literal, and an unknown
value stops startup with a configuration error.

`OPENSYMPHONY_SERVICE_TIER` can change the tier for one process, but only to a
tier the project allows. List the choices to permit more than the configured
one:

```yaml
routing:
  service_tier: standard
  allowed_service_tiers: [standard, fast]
```

`routing.service_tier_env` renames that variable. Choosing a model or a model
profile never changes the tier.

Codex reports the thread's tier before any turn starts. OpenSymphony refuses the
run if that tier is dearer than the authorized one, unknown, or missing. A
missing tier usually means the model does not support it. If Codex reports a
dearer tier during a turn, OpenSymphony stops the run. It never writes to
`~/.codex/config.toml`.

Desktop run details, the terminal UI and `GET /api/v1/runs/{run_id}` show the
model, reasoning effort, requested and effective tier, and the setting that
chose it. Faster tiers are highlighted. OpenSymphony shows no price multiplier
because Codex does not report one.

## Usage

Codex reports running totals for each thread. OpenSymphony saves them in the
workspace's `conversation.json` when a run completes, fails or is interrupted,
and adds only the increase to the issue's totals. Cached input is part of input,
and reasoning is part of output. Tokens a conversation used before OpenSymphony
started tracking the issue are not charged to it. If the earlier total is
unknown, the first report after the upgrade sets the starting point.

Helper threads that Codex starts during a run count toward the issue's totals
and the token limit when Codex reports their usage. A helper forked from another
thread starts with that thread's total, so OpenSymphony charges only the usage
since the fork.

Codex leaves the tokens it spends compacting a conversation out of its running
total. In one long recorded thread the total was 0.34% too low for that reason.

## Limits

```yaml
agent:
  max_runs_per_issue: 40
  max_tokens_per_issue: 50000000
```

Both are optional and unset by default. OpenSymphony checks them before each
run, so a run already in progress can pass the token limit. Once a limit is
reached, comments, state changes and restarts do not resume the issue. Raise the
limit and restart `opensymphony run`. Totals reset when the issue is completed.

ACP agents report usage only at the end of a turn, and only if they support it.
OpenSymphony reads those counters as totals for the session, as the ACP schema
defines them. An agent that reports per-turn counters instead is undercounted.
When an agent reports nothing, OpenSymphony logs a warning and the token limit
has no effect. Set `max_runs_per_issue` for ACP profiles.

These settings bound tokens, not credits. A credit budget would need the
following pieces, none of which exist yet:

1. A dated price table supplied by the operator, keyed by model and tier.
   OpenSymphony would ship no prices.
2. An estimate per run from the saved token split and effective tier, labelled
   as an estimate everywhere it appears.
3. Warning and stop thresholds per issue, project and day, checked at the same
   point as the token limit.
4. A stop for runs in progress, using the existing interrupt path.
5. A recorded operator override with an amount and an expiry.

## Upgrading from 4.2.3 or earlier

1. Stop `opensymphony run`.
2. If a project should use Fast or Ultrafast, add `routing.service_tier`.
   Without it, every new and resumed Codex run uses Standard.
3. Check for active states other than `Human Review` where workers only wait,
   and add them to `tracker.waiting_states`.
4. Consider setting `agent.max_tokens_per_issue` before the first run.
5. Start `opensymphony run`. Issues already in `Human Review` are parked, and
   their existing comments count as seen. Add a comment or move the issue if
   earlier feedback still needs work.

OpenSymphony does not edit `WORKFLOW.md`. Old text telling workers to poll can
stay, because the added instructions override it, but removing it saves tokens.

To return to 4.2.3, stop OpenSymphony and remove the settings on this page
first. That version rejects them.
