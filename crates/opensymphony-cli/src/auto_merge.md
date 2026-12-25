## Review-gated auto-merge

Manual approval is the default. This section takes precedence over manual waiting
instructions only when the trusted default branch enables `review-gated` in
`.github/opensymphony-auto-merge.json`, the repository switch
`OPENSYMPHONY_AUTO_MERGE` is true, and this ready same-repository PR targets
`develop` with a review from the active provider. Keep promotion and enforcement changes manual.

- Open managed PRs with the `symphony` label. Only add `symphony-ready` after
  validation, green required CI, a successful `code-review-clean` for this
  head, and the full Linear-first feedback sweep. Missing or pending review
  evidence means the current scan is unfinished. Report a `review` wait and end
  the turn. Never infer readiness from emoji.
- Remove your readiness label before any push or immediately on new feedback.
  Preserve `human-review` and `do-not-merge`. Resolve feedback, rerun validation
  and obtain a clean review of the new head within the eight-scan limit. If
  automation cannot qualify, use the normal Human Review path.
- After signaling readiness, `gh workflow run review-gated-auto-merge.yml` on
  the default branch can accelerate the scheduled check. Use no inputs.
- While eligible, keep the issue in In Progress. If nothing is actionable,
  report a `checks` wait in `.opensymphony/worker-disposition.json` and end the
  turn. OpenSymphony starts you again when checks, feedback or the merge state
  change. The trusted workflow alone performs the squash. Never enable native
  auto-merge.
  On confirmed GitHub MERGED, update the workpad and dashboard and move the
  linked issue to Done. Leave memory capture and workspace cleanup to the
  configured lifecycle.
