### Claude Code review

Apply this section when the active review provider is `claude`. The
`.github/workflows/claude-code-review.yml` workflow reviews each PR with a
Claude subscription. The review ledger and the eight-scan limit also apply.

- The first scan starts when a ready PR opens. Do not trigger it yourself.
- To re-trigger AI review, remove any existing `review-this` label and add it
  again (`gh pr edit <pr> --remove-label review-this`, then
  `gh pr edit <pr> --add-label review-this`). Ignore a missing-label error on
  removal.
- `github-actions[bot]` posts inline findings and a `## Claude Code review`
  summary comment that names the reviewed commit. A summary for the current
  head with `Result: no issues found` is a clean scan. Treat every other
  finding as actionable feedback in the PR sweep.
- If the `claude-review` job fails, or succeeds without a summary for the
  current head, the scan is incomplete. Read the job log. Report a missing
  token or an exhausted subscription limit as a blocker.
- If review-gated auto-merge is enabled, `code-review-clean` reads the result
  from the `claude-review` job for the current head, not from the comment.
- Never ask Claude to change code through GitHub. Implement fixes in this
  workspace.
