# Review-gated squash merges

Manual approval is the default. An operator can let GitHub squash eligible
same-repository PRs into `develop`. The workflow checks CI and the latest
review from the active provider against the same commit. The provider can be
`codex` or `claude`. The workflow leaves `main`, release promotion,
forks, drafts and changes to enforcement for maintainers.

## Install locally

For a new checkout, run `opensymphony init --target-branch develop --review-provider codex`
and complete [Codex review setup](codex-code-review-setup.md). To use Claude,
pass `--review-provider claude` and complete
[Claude Code review setup](claude-code-review-setup.md). For an existing
checkout, check the target and provider in `WORKFLOW.md`. Refresh the shared
push and land skills with `opensymphony update` after saving local edits.
Keep any repository-specific rules in `AGENTS.md`.

Run the offline installer from the initialized project root. OpenSymphony
requires the aggregate `rust` job, `acp-windows` and `typescript`. Other
projects supply their own unique GitHub Actions job names.

```bash
opensymphony update --auto-merge review-gated --required-check rust \
  --required-check acp-windows --required-check typescript --dry-run
opensymphony update --auto-merge review-gated --required-check rust \
  --required-check acp-windows --required-check typescript
git status --short
```

The CLI bundles `.github/workflows/review-gated-auto-merge.yml` and
`.github/scripts/review_gate.py`. It appends worker guidance if missing and
writes `.github/opensymphony-auto-merge.json` last. Repeating the command
preserves identical files. Omit all check flags to reuse installed names.
Supplying any names replaces the list. The CLI refuses symlinks and conflicting
gate assets. To upgrade a customized script or workflow, preserve it separately,
inspect the bundled version and reconcile the changes before committing.
The installer leaves GitHub permissions, rules and variables unchanged.

## Switch the review provider

The gate reads the active provider from `WORKFLOW.md` on the default branch, so
one command switches both:

```bash
opensymphony update --code-review claude
```

With a `review-gated` policy, the command also replaces gate files from an
earlier OpenSymphony release. `init` does the same when it records a provider.
The check name, the policy and the ruleset stay the same.

- For `claude`, the command stops before changing anything if you customized the
  gate script, the gate workflow or the parts of the Claude workflow that the
  gate reads. Move the customized file aside and run it again.
- `openhands` and `none` have no evidence that the gate can verify. The command
  warns you. `code-review-clean` stops updating, and PRs that require it stay
  blocked until you choose another provider or [roll back](#roll-back).

`gh` enables and disables the review workflows at once, but the gate changes only
when the files reach the default branch. Merge them soon after switching. That PR
changes enforcement, so a maintainer must merge it. The old gate still judges it
by the old provider. If that review is unavailable, use the ruleset bypass.

## Activate deliberately

1. Review and land the files through the normal manual process. The trusted
   copy belongs on the repository's **default branch**, including when that
   requires a separate manual promotion from `develop`. Confirm that branch
   selects `review-gated`, `develop` and `codex` or `claude`. Protect it and every promotion
   branch independently with human approval. Allow squash merges. Leave native
   auto-merge off and cancel any existing enrollment.
2. Create `human-review`, `do-not-merge`, `symphony` and `symphony-ready` labels.
   Hold any open PRs that should remain manual before enabling the project.
   Review repository write access and workflow changes. Check names pinned to
   GitHub Actions identify the app, so keep those job names unique across
   trusted workflows. Keep write permissions out of PR test jobs.
3. In **Settings → Rules → Rulesets**, create a branch ruleset targeting
   `refs/heads/develop`. Require a pull request, resolved review threads,
   up-to-date branches and the four required checks below. Select GitHub
   Actions as each check source. Zero required approvals lets qualifying PRs
   land without a manual wait. Any additional required approvals still apply.
   Restrict **Always allow** bypass to the designated maintainer team for
   deliberate direct pushes and documented manual exceptions. Keep Actions
   and automation accounts off that list. Inspect active rules with
   [Get rules for a branch](https://docs.github.com/en/rest/repos/rules#get-rules-for-a-branch).
4. Set the Actions repository variable `OPENSYMPHONY_AUTO_MERGE` to `true`
   only when ready. If GitHub needs a sample check to select its source,
   first put all open PRs on hold and run the workflow with the new ruleset
   disabled. The workflow can publish review checks while the ruleset is
   incomplete. Verify the sample, activate the complete ruleset and inspect
   the results before releasing holds.

For OpenSymphony, the required-check portion of the ruleset has this shape.

```json
{
  "type": "required_status_checks",
  "parameters": {
    "strict_required_status_checks_policy": true,
    "required_status_checks": [
      {"context": "rust", "integration_id": 15368},
      {"context": "acp-windows", "integration_id": 15368},
      {"context": "typescript", "integration_id": 15368},
      {"context": "code-review-clean", "integration_id": 15368}
    ]
  }
}
```

```bash
gh api repos/{owner}/{repo}/rules/branches/develop --paginate
gh workflow run review-gated-auto-merge.yml
```

The second command initiates a live reconciliation of **all** open
`develop` PRs. Run it only in an activated project.

## Worked example for a project with one CI job

Start in an initialized checkout. This example targets `develop`, uses
Codex or Claude review and has one GitHub Actions job called `workspace`. Find
the actual check names on a recent PR before choosing the flags.

```bash
gh repo view --json defaultBranchRef --jq .defaultBranchRef.name
gh pr checks 5 --json name,workflow --jq '.[] | [.workflow, .name] | @tsv'
opensymphony update --auto-merge review-gated --required-check workspace --dry-run
opensymphony update --auto-merge review-gated --required-check workspace
cat .github/opensymphony-auto-merge.json
```

The generated policy contains exactly two fields.

```json
{
  "mode": "review-gated",
  "required_checks": ["workspace"]
}
```

Use this JSON file for merge policy. The CLI has no `pull_requests` YAML
section. The gate supplies `code-review-clean` itself. Add it to the
GitHub ruleset alongside `workspace`, and leave it out of `required_checks`
in the JSON. Squash, current-head review, resolved threads, the eight-scan
limit and both hold labels are built in.

Land the generated files and refreshed push and land skills on the trusted
default branch. Set the CI workflow's top-level name to `ci` for immediate
reconciliation on completion. The check name remains `workspace`.
Follow the activation steps above. For a sole maintainer with admin access,
select **Repository admin** and **Always allow** on the new `develop`
ruleset only. This grants the exception to every repository admin. Choose
a dedicated maintainer team instead if other admins should remain subject
to the rules. Keep existing deletion and force-push protections separate.

Verify that the effective rules require a PR with resolved conversations
and both strict checks from GitHub Actions (app ID `15368`). Inspect open
PRs and add holds before switching on automation. A PR without the
`symphony` label can qualify without a worker readiness signal.

```bash
gh api 'repos/{owner}/{repo}/rules/branches/develop' --paginate
gh label list --limit 100
gh pr list --base develop --state open
```

After completing the checks, activate and verify the workflow.

```bash
gh variable set OPENSYMPHONY_AUTO_MERGE --body true
gh workflow run review-gated-auto-merge.yml
gh run list --workflow review-gated-auto-merge.yml --limit 3
```

A successful run with no open PRs confirms workflow execution. On the
next eligible PR, verify that `workspace` and `code-review-clean` both
succeed on the latest commit and that GitHub records the squash. For a
managed PR, also check that the worker added `symphony-ready` after the
review. Use the read-only inspection command below to diagnose a hold.

## Inspect a pull request

From a trusted checkout with authenticated `gh`, inspect the review and
successful job names without publishing a check or requesting a merge.

```bash
GITHUB_REPOSITORY=kumanday/OpenSymphony python3 -I .github/scripts/review_gate.py --pr 266
GITHUB_REPOSITORY=kumanday/OpenSymphony python3 -I .github/scripts/review_gate.py --pr 267
```

Both examples have green CI. PR #266 has a clean review on `dbd757b`.
PR #267 has a clean review on `fafed1f` and a final head of `b0a4cf6`.
The script reports a stale review for #267. Both PRs are already merged.

## How the workflow decides

The workflow runs on issue-comment events, completion of the `ci` and
`claude-code-review` workflows, manual dispatch on the default branch and a 15-minute schedule. The schedule
also picks up label changes and projects with differently named CI workflows.
Each run reads the trusted default branch at the event SHA and verifies it
is still current. It uses the job token with read access to Actions, issues and PRs,
write access to [checks](https://docs.github.com/en/rest/checks/runs)
and contents for the squash. It reads PR metadata through GitHub APIs.
It never checks out a proposed branch or runs its code or artifacts.

- With `codex`, `code-review-clean` requires the Codex App (1144995), bot (199175422)
  and verified editor for an edited summary. The single structured
  `codex-review-state:v1` entry must mark code review completed on the full
  head SHA with both finding flags false. Unresolved threads, requested
  changes, hidden summaries, malformed data and stale commits block success.
  A missing or running scan stays pending. Reactions, arbitrary comments
  and a successful job that skipped its review step give no clearance.
- With `claude`, the gate reads the latest `claude-code-review` run for the full
  head SHA. The run title must name this PR and target branch, and GitHub must
  list no other PR for that run, so one head cannot serve two open PRs. The
  `claude-review` job must succeed, including its `Post the review summary` and
  `Confirm a clean review` steps. The second step runs only when Claude returned
  zero findings. Comments give no clearance, because any workflow can post as
  `github-actions[bot]`. A missing, running or newly requested scan stays
  pending. A PR that changes `claude-code-review.yml` cannot get a clean result.
  More than seven `review-this` requests exceed the scan limit.
- **Keep `CLAUDE.md` and Claude hooks self-contained.** The gate holds changes to
  `CLAUDE.md` and `.claude/`, but not to other files they use. The Claude review
  reads those files from the PR head. If `CLAUDE.md` imports
  `@docs/review-rules.md`, or a hook runs a script from the repository, a PR can
  edit that file, influence its own review and merge without a maintainer. Put
  the rules directly in `CLAUDE.md` and the commands directly in the hook.
- The gate requires successful completed checks for the head, an active
  ruleset and a clean GitHub merge state. It checks both paths of renames.
  Changes under `.github/`, shared skills, workflow and agent instructions
  (including nested `AGENTS.md` and `CLAUDE.md` files), `.claude/`, `.mcp.json`,
  project config and the gate installer stay manual. Dependabot follows the
  same rules. A human comment or nonempty review summary submitted or edited at
  or after the review result pauses automation. With `claude`, that applies from
  the start of the scan, because Claude reads its input then. Resume after a fresh review
  of a remediated commit or hand off to a maintainer.
  Use a hold label for durable intervention. A human may merge manually
  under normal protections or use an authorized exception when a fork,
  unsupported review or scan ceiling precludes the required check.
- Workers open PRs with `symphony`. They add `symphony-ready` after the
  verified summary, green CI, validation and the Linear-first feedback sweep.
  The workflow verifies that timing. The worker owns Linear access and removes
  readiness before pushing or responding to new feedback. Preserve operator
  holds. Follow the workpad ledger for the eight-scan cap. The workflow
  rejects more than seven explicit requests in addition to the initial scan.
  It never requests a scan. If the final fix needs local review, hand it off
  for manual landing. Incomplete API evidence, including more than 100
  comments, labels, reviews, threads or check runs, blocks automation.
- The workflow rereads checks, review, labels, head and base before a
  [SHA-bound squash request](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request).
  GitHub enforces the expected head and active rules at merge time. The API
  lacks atomic conditions for a label change, comment edit or base retarget.
  Keep independent protections on other branches. Cancel running jobs before
  intervening in a race. A rejected request leaves no standing enrollment.
- While eligible, keep the issue In Progress and monitor the PR. After GitHub
  confirms MERGED on the attached PR, finalize the handoff and dashboard,
  then move the issue to Done. Normal terminal reconciliation handles capture
  and cleanup according to project settings.

## Roll back

Set `OPENSYMPHONY_AUTO_MERGE` to `false`, cancel in-flight jobs and verify
which PRs, if any, merged. Restore the manual ruleset, including human review
and CI, and remove the required `code-review-clean` check before relying on
manual landing. Run `opensymphony update --auto-merge manual`, review the
policy diff and land it on the trusted default branch. The disabled workflow
and saved CI names can remain installed.
