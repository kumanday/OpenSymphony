# OpenHands PR Review - Human Setup Guide

This document covers the remaining human checks for the OpenHands PR review
workflow.

> **Using a ChatGPT subscription instead?** OpenSymphony also supports Codex
> code review as the PR review provider — no GitHub Actions workflow, no
> per-token API key, and a separate code-review usage pool. See
> [codex-code-review-setup.md](codex-code-review-setup.md), including
> instructions for switching an existing repo between providers. To use a Claude
> subscription, see [claude-code-review-setup.md](claude-code-review-setup.md).

`opensymphony init` now tries to configure the GitHub Actions variables and
label automatically when `gh` is installed and can access the target repository.
It also prompts you to commit and push the generated OpenSymphony files so this
workflow is present in GitHub before agents start opening story PRs.
Use this guide to verify that setup, finish anything you skipped, or complete
the fallback path when GitHub automation was unavailable.

Useful references:

- Plugin page with installation details: https://github.com/OpenHands/extensions/tree/main/plugins/pr-review
- Official OpenHands guide: https://docs.openhands.dev/sdk/guides/github-workflows/pr-review

## Prerequisites

- Repository admin access to configure GitHub settings
- An LLM provider account for the review model you want to use
- GitHub Actions enabled for the repository

## Setup Steps

### 1. Configure Repository Secrets

Go to: **Settings → Secrets and variables → Actions**

Verify or add the following **Secret**:

| Name | Value |
|------|-------|
| `AI_REVIEW_API_KEY` | Your AI review provider API key |

The scaffolded workflow uses `AI_REVIEW_API_KEY` as the only required review
secret name.

### 2. Configure Repository Variables

Go to: **Settings → Secrets and variables → Actions → Variables tab**

Verify or add the following **Variables**:

| Name | Value | Description |
|------|-------|-------------|
| `AI_REVIEW_PROVIDER_KIND` | `openai-compatible` | Provider type |
| `AI_REVIEW_MODEL_ID` | `accounts/fireworks/models/glm-5p1` | Model identifier |
| `AI_REVIEW_BASE_URL` | `https://api.fireworks.ai/inference/v1` | API base URL |
| `AI_REVIEW_STYLE` | `standard` | Review style (standard, strict, lenient) |
| `AI_REVIEW_REQUIRE_EVIDENCE` | `true` | Require Evidence section in PRs |

### 3. Create the Manual Rerun Label

Go to: **Issues → Labels → New label**

Create:

- **Name:** `review-this`
- **Description:** `Trigger AI PR review`
- **Color:** Any (suggested: `#0052CC` blue)

Adding this label to a same-repo PR will retrigger the review workflow. If
`opensymphony init` had working `gh` access, it may already have created or
updated this label for you.

### 4. Allow the OpenHands Action (if restricted)

If your organization restricts Actions:

Go to: **Settings → Actions → General**

Under "Actions permissions":
- Select "Allow select actions"
- Add `OpenHands/extensions` to the allowlist
- Or use your organization's standard third-party action review process

### 5. Verify the pinned OpenHands Extensions SHA

The scaffolded workflow should already pin the plugin to this commit from `OpenHands/extensions`:

- `9e5bb49dbe61bdb364c89c10c7307c38139e9532`

Verify that `.github/workflows/ai-pr-review.yml` uses the same SHA in **both** places:

- the `uses:` line
- the `extensions-version:` input

Example:
```yaml
uses: OpenHands/extensions/plugins/pr-review@9e5bb49dbe61bdb364c89c10c7307c38139e9532
with:
  extensions-version: 9e5bb49dbe61bdb364c89c10c7307c38139e9532
```

### 6. Branch Protection Settings (Recommended)

Go to: **Settings → Branches → Add rule**

For your protected branch (e.g., `main`):

- [x] Require a pull request before merging
- [x] Require at least one human approval
- [x] Require review from Code Owners (if CODEOWNERS exists)
- [x] Dismiss stale approvals when new commits are pushed
- [x] Require conversation resolution before merging

**Important:** Do NOT make the AI review workflow a required status check. The hardened default intentionally excludes fork PRs and Dependabot PRs.

### 7. CODEOWNERS (if not exists)

If the repository doesn't have a `CODEOWNERS` file, create one at `.github/CODEOWNERS`:

```text
# Example only - replace with real maintainers
*                     @your-org/maintainers
/crates/opensymphony-orchestrator/  @your-org/orchestration-team
/crates/opensymphony-linear/         @your-org/integrations-team
/crates/opensymphony-openhands/      @your-org/runtime-team
```

**Note:** Use real GitHub usernames or team names, not the examples above.

## Validation Checklist

After setup, verify the system works:

1. **Open a same-repo non-draft PR with a deliberate bug**
   - Expected: AI review runs and posts inline or review comments

2. **Push another commit to the same PR**
   - Expected: Previous in-progress run is canceled and a new run starts

3. **Mark a draft PR as ready for review**
   - Expected: Workflow runs

4. **Add the `review-this` label to a same-repo PR**
   - Expected: Workflow reruns

5. **Open a PR without a meaningful `Evidence` section**
   - Expected: The review flags missing or weak proof when the change is substantive

6. **Open a Dependabot PR**
   - Expected: Workflow is skipped by design

7. **Open a fork PR**
   - Expected: Workflow is skipped by design in the hardened default setup

## Troubleshooting

### Workflow doesn't run

- Check that the PR is not a draft
- Check that the PR is from the same repository (not a fork)
- Check that the author is not Dependabot
- Check that Actions are enabled in repository settings

### `opensymphony init` could not automate GitHub setup

- Install GitHub CLI if `gh` is missing: https://cli.github.com/
- Sign in with `gh auth login`
- Make sure the signed-in account can manage repository Actions settings and
  labels
- Re-run `opensymphony init` or use the printed fallback `gh` commands from the
  target repo root

### "Missing repository variable" errors

- Verify all variables in step 2 are set
- Check variable names match exactly (case-sensitive)

### "Missing secret" errors

- Verify `AI_REVIEW_API_KEY` is set
- Check the secret is available to Actions (not environment-scoped only)

### No review comments posted

- Check the workflow logs for errors
- Verify the LLM provider is responding
- Check that the PR has actual code changes (not just documentation)

## Security Considerations

### Fork PRs are intentionally excluded

The default implementation does **not** expose the LLM secret to fork PR workflows. This is a security feature, not a bug.

**Do not** enable any of the following unless you explicitly accept the risk:
- Sending secrets to fork PR workflows
- Sending write tokens to fork PR workflows
- Changing this workflow to `pull_request_target`

### Secret minimization

The workflow only receives:
- `AI_REVIEW_API_KEY` for the review LLM
- The automatic `GITHUB_TOKEN`, scoped by the workflow job permissions, to post
  review comments as `github-actions[bot]`

No deployment credentials, cloud keys, package publishing tokens, or database secrets are exposed.

### GitHub-hosted runners

Keep this workflow on GitHub-hosted runners (`ubuntu-24.04`). Do not move to self-hosted runners unless you have separately reviewed the security model for untrusted repository content.

## Optional: Switching Providers Later

To switch to another OpenAI-compatible provider:

1. Update repository variables:
   - `AI_REVIEW_MODEL_ID` = the provider's model ID
   - `AI_REVIEW_BASE_URL` = the provider's OpenAI-compatible base URL

2. Keep using the same `AI_REVIEW_API_KEY` secret name

3. Leave `AI_REVIEW_PROVIDER_KIND=openai-compatible`

## Optional: LiteLLM-Native Mode

To use a native LiteLLM provider route instead of OpenAI-compatible:

1. Set `AI_REVIEW_PROVIDER_KIND=litellm-native`
2. Set `AI_REVIEW_MODEL_ID` to the full LiteLLM-native model name
3. Set `AI_REVIEW_BASE_URL` only if the native route needs it

Example for native Fireworks:
- `AI_REVIEW_PROVIDER_KIND` = `litellm-native`
- `AI_REVIEW_MODEL_ID` = `fireworks_ai/accounts/fireworks/models/glm-5p1`
- `AI_REVIEW_BASE_URL` = (empty)

## Future Enhancements (Not Implemented)

### Fork PR Support

If maintainers later want AI reviews on fork PRs, the least-bad path is a **separate** workflow based on the official OpenHands label/reviewer gating pattern, with:
- `pull_request_target` trigger
- Maintainer-only triggering
- Strong warnings about prompt-injection and privileged-workflow risks

### Laminar Evaluation and A/B Testing

OpenHands supports:
- Multiple comma-separated models for randomized A/B selection
- Laminar observability and post-hoc evaluation

Do not implement unless explicitly requested.

## Support

For issues with the OpenHands action:
- https://github.com/OpenHands/extensions/issues

For issues with this repository's configuration:
- File an issue in this repository

For Fireworks API issues:
- https://docs.fireworks.ai/
