---
name: push
description:
  Push current branch changes to origin and create or update the corresponding
  pull request; use when asked to push, publish updates, or create pull request.
---

# Push

## Prerequisites

- `gh` CLI is installed and available in `PATH`.
- `gh auth status` succeeds for GitHub operations in this repo.

## Goals

- Push current branch changes to `origin` safely.
- Create a PR if none exists for the branch, otherwise update the existing PR.
- Keep branch history clean when remote has moved.

## Related Skills

- `pull`: use this when push is rejected or sync is not clean (non-fast-forward,
  merge conflict risk, or stale branch).

## Steps

1. Identify current branch and confirm remote state.
2. Run validation that matches the target repository before pushing:
   - First inspect repo instructions (`AGENTS.md`, `README`, package scripts,
     Makefile, CI config) and the changed files.
   - Prefer the repo's documented fast validation command when one exists.
   - Otherwise choose the smallest relevant checks for the diff, such as
     formatting/lint/type-check/test commands for touched languages.
   - Always run a whitespace/conflict-marker check such as `git diff --check`.
   - If no runnable validation is available, state that explicitly before
     pushing.
3. Push branch to `origin` with upstream tracking if needed, using whatever
   remote URL is already configured.
4. If push is not clean/rejected:
   - If the failure is a non-fast-forward or sync problem, run the `pull`
     skill to merge the configured target branch, resolve conflicts, and rerun
     validation.
   - Push again; use `--force-with-lease` only when history was rewritten.
   - If the failure is due to auth, permissions, or workflow restrictions on
     the configured remote, stop and surface the exact error instead of
     rewriting remotes or switching protocols as a workaround.

5. Determine the PR state and intended base. Prepare the description and
   complete the checks below before creating or editing a PR.
   - Read `WORKFLOW.md` `Target branch:` and use it as the PR base.
   - For a new PR, use the configured target branch.
   - For an open PR, check whether its base needs correction.
   - If branch is tied to a closed/merged PR, create a new branch + PR.
   - Write a proper PR title that clearly describes the change outcome
   - For branch updates, explicitly reconsider whether current PR title still
     matches the latest scope; update it if it no longer does.
6. Write/update PR body explicitly using `.github/pull_request_template.md`:
   - Fill required sections with concrete content. Omit empty optional sections.
   - For transferable findings use the `### Engineering handoff` format in the
     memory skill. Recheck it after review. Write from shareable repository
     evidence and exclude private tracker text, credentials and local paths.
   - Replace all placeholder comments (`<!-- ... -->`).
   - Keep bullets/checkboxes where template expects them.
   - If PR already exists, refresh body content so it reflects the total PR
     scope (all intended work on the branch), not just the newest commits,
     including newly added work, removed work, or changed approach.
   - Do not reuse stale description text from earlier iterations.
7. Check the draft locally before publication. On v4 use
   `opensymphony memory lint --pr-body < "$PR_BODY_FILE"`. Resolve findings
   and run any project checker. Inspect the complete draft for confidential
   information even when checks pass. Create or edit with that same file.
8. Reply with the PR URL from `gh pr view`.

## Commands

```sh
# Identify branch
branch=$(git branch --show-current)

# Minimal validation gate. Add the repo's documented checks for your diff.
git diff --check

# Examples only; run the ones that apply to the target repo:
# npm test
# cargo test
# pytest
# go test ./...
# make test

# Initial push: respect the current origin remote.
git push -u origin HEAD

# If that failed because the remote moved, use the pull skill. After
# pull-skill resolution and re-validation, retry the normal push:
git push -u origin HEAD

# If the configured remote rejects the push for auth, permissions, or workflow
# restrictions, stop and surface the exact error.

# Only if history was rewritten locally:
git push --force-with-lease origin HEAD

# Ensure a PR exists (create only if missing)
target_branch=$(awk -F': *' '/^Target branch:/ { branch=$2; gsub(/`/, "", branch); gsub(/\r/, "", branch); gsub(/^[ \t]+|[ \t]+$/, "", branch); print branch; exit }' WORKFLOW.md)
if [ -z "$target_branch" ]; then
  echo "WORKFLOW.md is missing a Target branch marker; run opensymphony update --target-branch <branch> before creating or retargeting a PR." >&2
  exit 1
fi
pr_state=$(gh pr view --json state -q .state 2>/dev/null || true)
if [ "$pr_state" = "MERGED" ] || [ "$pr_state" = "CLOSED" ]; then
  echo "Current branch is tied to a closed PR; create a new branch + PR." >&2
  exit 1
fi

# Prepare the complete description in a private file outside the checkout.
# Review the intended audience, citations and diff before running these commands.
: "${PR_BODY_FILE:?Set PR_BODY_FILE to the reviewed draft}"
: "${PR_TITLE:?Set PR_TITLE to the reviewed title}"
if opensymphony memory lint --help 2>/dev/null | grep -q -- '--pr-body'; then
  opensymphony memory lint --pr-body < "$PR_BODY_FILE" || exit 1
fi
if [ -x scripts/check-pr-body ]; then
  scripts/check-pr-body "$PR_BODY_FILE" || exit 1
elif grep -Eq '<!--|TODO|TBD' "$PR_BODY_FILE"; then
  echo "Remove template placeholders before publishing." >&2
  exit 1
fi
if [ -z "$pr_state" ]; then
  gh pr create --base "$target_branch" --title "$PR_TITLE" --body-file "$PR_BODY_FILE"
else
  gh pr edit --base "$target_branch" --title "$PR_TITLE" --body-file "$PR_BODY_FILE"
fi

# Show PR URL for the reply
gh pr view --json url -q .url
```

## Notes

- Do not use `--force`; only use `--force-with-lease` as the last resort.
- Distinguish sync problems from remote auth/permission problems:
  - Use the `pull` skill for non-fast-forward or stale-branch issues.
  - Surface auth, permissions, or workflow restrictions directly instead of
    changing remotes or protocols.
