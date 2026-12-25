# Claude Code review setup

OpenSymphony can review pull requests with your Claude subscription through
[Claude Code GitHub Actions](https://code.claude.com/docs/en/github-actions).
Reviews share your plan's normal usage limits with your other Claude Code
sessions. They also use GitHub Actions minutes.

## Requirements

- A Claude Pro, Max, Ultra, Team or Enterprise plan
- Claude Code installed locally, to create the token
- Permission to manage Actions secrets and labels in the repository

The workflow posts with the repository's built-in Actions token, so you do not
need to install the Claude GitHub App.

## Set up a new project

1. Select `claude` in the `opensymphony init` prompt, or pass the flag:

   ```bash
   opensymphony init --review-provider claude
   ```

   This writes `.github/workflows/claude-code-review.yml`, the shared review
   guide and the `claude` instructions in `WORKFLOW.md`.

2. Create a token. Sign in with the Claude account that should fund reviews.
   The token lasts one year.

   ```bash
   claude setup-token
   ```

3. Save the token as a repository secret. Paste it when `gh` asks.

   ```bash
   gh secret set CLAUDE_CODE_OAUTH_TOKEN
   ```

4. Create the label that requests another review.

   ```bash
   gh label create review-this --description 'Trigger AI PR review' --color d73a4a --force
   ```

5. Commit the generated files and merge them into the branch your PRs target.
6. Open a small test PR. The `claude-review` job should post a
   `## Claude Code review` comment that names the reviewed commit.

If the repository has a review workflow from another provider, `init` offers to
disable it through `gh` or prints the command. If the Claude workflow was already
in the repository, `init` offers to enable it the same way. With
`--configure-github` it makes both changes without asking.

If you keep a `WORKFLOW.md` that names another provider, `init` leaves both
workflows unchanged on GitHub. Run `opensymphony update --code-review claude` to
switch `WORKFLOW.md` and the workflows together.

`init` can do steps 3 and 4 when `gh` has access to the repository. It offers to
save the token when `CLAUDE_CODE_OAUTH_TOKEN` is set in your shell. For scripts,
name the variable that holds the token:

```bash
opensymphony init --non-interactive --review-provider claude \
  --configure-github --ai-review-secret-env CLAUDE_CODE_OAUTH_TOKEN
```

The token belongs to one person's subscription. Do not store it as a shared
organization secret.

## Switch an existing project

```bash
opensymphony update --code-review claude
```

The command records `claude` in `WORKFLOW.md`, adds the re-review instructions
and installs the workflow if it is missing. An existing Claude workflow keeps
your edits and is enabled through `gh`. An existing OpenHands review workflow is
disabled. Complete steps 2-6 above. If you are leaving Codex, turn off automatic
reviews for the repository in Codex settings so PRs do not get two reviews.

To leave Claude, choose another provider. The command disables the Claude
workflow and keeps the file.

```bash
opensymphony update --code-review codex
```

## How reviews run

- A review starts when a PR opens ready for review or leaves draft. Pushes do
  not start one.
- Removing and adding the `review-this` label starts another full review. Agents
  do this after fixes, within the eight-scan limit in `WORKFLOW.md`.
- Drafts, fork PRs and Dependabot PRs are skipped.
- Findings appear as inline comments from `github-actions[bot]`. The summary
  comment gives the commit and either `no issues found` or the finding count.
- The review reads `.agents/skills/custom-codereview-guide.md` from the PR's base
  commit, so a PR cannot change its own review rules.
- The workflow collects the diff, commits, PR description and earlier comments
  into files. Claude can read those files and the checkout, and post inline
  comments. It has no shell, and the job token cannot push code.
- The workflow removes the subscription token, the job token and text that looks
  like a Claude or GitHub token from the summary before posting it.

To choose a model, add a line such as `--model claude-sonnet-5-6` to
`claude_args` in the workflow. Without it, Claude Code uses its default for your
plan.

[Review-gated auto-merge](review-gated-auto-merge.md) accepts Claude reviews.
Switching the provider also switches an installed gate. If you customize the
workflow, keep its name, `run-name`, the `claude-review` job name and the last two
step names, because the gate reads them. In a central multi-repository
configuration, set the review profile's `provider` to `github` for repositories
that use Claude review.

## Troubleshooting

| Symptom | What to do |
|---|---|
| The job passes with a warning and posts no summary | Set the `CLAUDE_CODE_OAUTH_TOKEN` secret |
| The Claude step reports an authentication error | Run `claude setup-token` again and replace the secret |
| The Claude step reports a usage limit | Wait for the plan limit to reset, then add `review-this` again |
| The action rejects a non-human actor | Add the bot that opens or labels PRs to `allowed_bots` in the workflow |
| Adding `review-this` does nothing | Remove the label first, then add it again |
