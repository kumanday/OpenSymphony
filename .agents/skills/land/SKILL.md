---
name: land
description:
  Land a PR by resolving conflicts, checking CI results, and
  reconciling manual or automatic merges. Use when asked to shepherd a PR to
  completion.
---

# Land

## Goals

- Ensure the PR is conflict-free with the configured target branch.
- Keep CI green and fix failures when they occur.
- Address all review feedback.
- Confirm PR is ready for merge (green CI, no unresolved comments).
- Leave merging to the operator or the trusted repository workflow. Never
  run a merge command, enable auto-merge or bypass branch protection.

## Preconditions

- `gh` CLI is authenticated.
- You are on the PR branch with a clean working tree.

## Steps

1. Identify the attached PR for the current attempt. Verify repository,
   target and head. If GitHub reports `MERGED`, reconcile the workpad,
   handoff and issue under `WORKFLOW.md` before any further branch work.
   Stop on a closed, unmerged PR.
2. Confirm the full gauntlet is green locally before any push.
3. If the working tree has uncommitted changes, commit with the `commit` skill
   and push with the `push` skill before proceeding.
4. Check mergeability and conflicts against the configured target branch.
5. If conflicts exist, use the `pull` skill to fetch/merge `origin/<target-branch>`
   and resolve conflicts, then use the `push` skill to publish the updated branch.
6. Address any Linear issue comments and PR review comments before merging
   (see Review Handling below).
7. Read the check results once. If checks are still running, report a `checks`
   wait in `.opensymphony/worker-disposition.json` and end the turn. OpenSymphony
   starts you again when they finish.
8. If checks fail, pull logs, fix the issue, commit with the `commit` skill,
   push with the `push` skill, and re-run checks.
9. After validation and review, check the PR state again. Keep eligible
   PRs in `In Progress`. For manual approval, use `Human Review` or preserve
   an existing `Merging` decision. Reconcile a verified merge under
   `WORKFLOW.md`.
10. **Context guard:** Before implementing review feedback, confirm it does not
    conflict with the user's stated intent or task context. If it conflicts,
    respond inline with a justification and ask the user before changing code.
11. **Pushback template:** When disagreeing, reply inline with: acknowledge +
    rationale + offer alternative.
12. **Ambiguity gate:** When ambiguity blocks progress, use the clarification
    flow (assign PR to current GH user, mention them, report a `human` wait and end the turn). Do not
    implement until ambiguity is resolved.
    - If you are confident you know better than the reviewer, you may proceed
      without asking the user, but reply inline with your rationale.
13. **Per-comment mode:** For each review comment, choose one of: accept,
    clarify, or push back. Reply inline stating the mode before changing code.
14. **Reply before change:** Always respond with intended action before pushing
    code changes.

## Commands

```
# Ensure branch and PR context
branch=$(git branch --show-current)
pr_number=$(gh pr view --json number -q .number)
pr_title=$(gh pr view --json title -q .title)
pr_body=$(gh pr view --json body -q .body)
target_branch=$(awk -F': *' '/^Target branch:/ { branch=$2; gsub(/`/, "", branch); gsub(/\r/, "", branch); gsub(/^[ \t]+|[ \t]+$/, "", branch); print branch; exit }' WORKFLOW.md)
if [ -z "$target_branch" ]; then
  echo "WORKFLOW.md is missing a Target branch marker; run opensymphony update --target-branch <branch> before landing." >&2
  exit 1
fi
current_base=$(gh pr view --json baseRefName -q .baseRefName)
if [ "$current_base" != "$target_branch" ]; then
  gh pr edit --base "$target_branch"
fi

# Check mergeability and conflicts
mergeable=$(gh pr view --json mergeable -q .mergeable)

if [ "$mergeable" = "CONFLICTING" ]; then
  # Run the `pull` skill to handle fetch + merge + conflict resolution.
  # Then run the `push` skill to publish the updated branch.
fi

# Check for unresolved review comments
unresolved=$(gh pr view --json reviewDecision,reviews -q '.reviewDecision')
if [ "$unresolved" = "REVIEW_REQUIRED" ]; then
  echo "Review required - address feedback before merging"
fi

# Read the check results once. Exit code 8 means some are still running.
checks=0
gh pr checks || checks=$?
if [ "$checks" -eq 8 ]; then
  echo "Checks are running. Report a checks wait and end the turn."
  exit 0
elif [ "$checks" -ne 0 ]; then
  # Identify failing run and inspect logs
  # gh run list --branch "$branch"
  # gh run view <run-id> --log
  exit 1
fi

# Check whether the PR has already merged
gh pr view "$pr_number" --json state,baseRefName,headRefOid,mergeCommit,labels
echo "Follow WORKFLOW.md for merge reconciliation."
```

## Failure Handling

- If checks fail, pull details with `gh pr checks` and `gh run view --log`, then
  fix locally, commit with the `commit` skill, push with the `push` skill, and
  report a `checks` wait.
- Investigate flaky checks and confirm a passing rerun for the current head.
- If CI pushes an auto-fix commit (authored by GitHub Actions), it does not
  trigger a fresh CI run. Detect the updated PR head, pull locally, merge the
  configured target branch if needed, add a real author commit, and force-push
  to retrigger CI, then report a `checks` wait.
- If all jobs fail with corrupted pnpm lockfile errors on the merge commit, the
  remediation is to fetch latest `origin/<target-branch>`, merge, force-push,
  and rerun CI.
- If mergeability is `UNKNOWN`, re-check once after a few seconds. If it is
  still unknown, continue with the other steps and check it again last.
- Do not merge while review comments are outstanding.
- Keep `human-review` and `do-not-merge` holds in place. Withdraw
  `symphony-ready` on blocking feedback or before any branch update.
  A new head needs a fresh clean review, including after a CI or conflict
  fix. At the scan limit send outstanding work to a human.
- If the remote PR branch advanced due to your own prior force-push or merge,
  avoid redundant merges; re-run the formatter locally if needed and
  `git push --force-with-lease`.

## Review Handling

This repo uses an automated AI review provider configured under
`Automated AI PR review` in `WORKFLOW.md`: the OpenHands PR Review
plugin (GitHub Actions), Codex code review (Codex GitHub integration) or Claude
Code review (GitHub Actions).
Reviews post as inline comments on specific lines of code.

Before inspecting GitHub review comments, fetch the latest Linear issue comments
with `.agents/skills/linear/queries/issue_comments.graphql`. Treat unresolved,
actionable operator comments there as blocking review feedback even when the PR
has no new GitHub comments.

### AI Review Comments

AI reviews are posted by GitHub Actions with `openhands-review` as the job
name (openhands provider), with `claude-review` (claude provider) or by the Codex connector bot
(`chatgpt-codex-connector`, codex provider). They are advisory only and do not
count as required approvals.

To address AI review feedback:
1. Read the inline comment on the specific line
2. Decide whether to: accept (implement fix), clarify (explain why current code
   is correct), or push back (disagree with reasoning)
3. Reply inline to the review comment explaining your action
4. If accepting, implement the fix, commit, and push
5. Consult the workpad review ledger. A clean completed scan for the current
   head ends automated review. Request another full scan only after remediation
   changes the head and fewer than eight scans have completed. Count the
   opening scan as scan 1.
6. After scan 8, use exact-commit local review for later fixes or merge-conflict
   resolution and never request a ninth automated scan.

For an explicit OpenHands or Claude re-trigger, remove any existing `review-this` label
and add it again. For Codex, post a comment that is exactly `@codex review`.

Never ask the review bot to make code changes. In particular, never mention
`@codex` with any text other than the exact phrase `@codex review`; other
mentions start a Codex cloud task that bills general Codex usage and edits
code outside this workspace.

Use the explicit review-comment reply endpoint for inline AI review threads:

```bash
# Find the numeric top-level review comment id.
gh api /repos/{owner}/{repo}/pulls/<pr_number>/comments --paginate \
  --jq '.[] | {id, in_reply_to_id, path, body, html_url}'

# Reply in the same inline thread. If the target comment has in_reply_to_id,
# use that parent id; GitHub does not support replies to replies.
jq -nc --arg body "Fixed in <commit-sha>: <brief resolution>" '{body:$body}' |
  gh api -X POST \
    /repos/{owner}/{repo}/pulls/<pr_number>/comments/<top_level_review_comment_id>/replies \
    --input -

# Verify the reply landed in-thread.
gh api /repos/{owner}/{repo}/pulls/<pr_number>/comments --paginate \
  --jq '.[] | select(.in_reply_to_id == <top_level_review_comment_id>) | {id, body, html_url}'
```

Use the numeric REST `id`, not the GraphQL `node_id` (`PRRC_...`) or a URL
fragment. Do not use top-level PR comments, issue comments, or the
repository-wide `/pulls/comments` endpoint when replying to inline review
feedback.

### Human Review Comments

Human review comments are blocking and must be addressed (responded to and
resolved) before requesting a new review or merging.

- If multiple reviewers comment in the same thread, respond to each comment
  (batching is fine) before closing the thread.
- Fetch review comments via `gh api`:
  ```
  # List PR review comments (inline feedback)
  gh api repos/{owner}/{repo}/pulls/<pr_number>/comments

  # PR issue comments (top-level discussion)
  gh api repos/{owner}/{repo}/issues/<pr_number>/comments
  ```
- Reply to a specific review comment:
  ```
  jq -nc --arg body "Your response here" '{body:$body}' |
    gh api -X POST \
      /repos/{owner}/{repo}/pulls/<pr_number>/comments/<top_level_review_comment_id>/replies \
      --input -
  ```
- `<top_level_review_comment_id>` must be the numeric review comment `id` (e.g.,
  `2710521800`), not the GraphQL node id (e.g., `PRRC_...`). If the comment is
  itself a reply, use its `in_reply_to_id` parent.

### Review Response Format

For each review comment:
1. Acknowledge the feedback
2. State your intended action (implementing fix / deferring / declining)
3. If implementing, briefly describe the fix
4. If deferring or declining, provide rationale

Example response:
```
Acknowledged. Implementing fix by adding null check before the cast.
Commit: abc123
```

## Scope + PR Metadata

- The PR title and description should reflect the full scope of the change, not
  just the most recent fix.
- If review feedback expands scope, decide whether to include it now or defer
  it. You can accept, defer, or decline feedback. If deferring or declining,
  explain why (e.g., out-of-scope, conflicts with intent, unnecessary).
- Correctness issues raised in review comments should be addressed. If you plan
  to defer or decline a correctness concern, validate first and explain why the
  concern does not apply.
- Classify each review comment as one of: correctness, design, style,
  clarification, scope.
- For correctness feedback, provide concrete validation (test, log, or
  reasoning) before closing it.
- When accepting feedback, include a one-line rationale in the root-level
  update.
- When declining feedback, offer a brief alternative or follow-up trigger.
- Prefer a single consolidated "review addressed" root-level comment after a
  batch of fixes instead of many small updates.
- For doc feedback, confirm the doc change matches behavior (no doc-only edits
  to appease review).
