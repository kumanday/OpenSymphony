---
name: integration-manager
description: |
  Manage integration task dependencies, merge sub-task branches, and trigger
  validation. Use when assigned an Integration Issue in Linear.
---

# Integration Manager

## Workflow

1.  Identify the integration issue in Linear.
2.  Determine all sub-task issues that this integration issue depends on.
3.  For each sub-task:
    - Retrieve its branch name (e.g., `task/<issue-id>`).
    - Fetch and merge the branch into the integration branch.
    - Resolve conflicts (see `pull` skill for guidance).
4.  Execute the global validation suite defined in `VALIDATION.md`.
5.  If validation passes, update the Linear issue.
6.  If validation fails, transition the issue to `Rework` and report the failing tests.

## Rules

- **Only** proceed with integration after verifying all sub-tasks are in a terminal state (e.g., `Done`).
- **Always** execute tests in `VALIDATION.md` before approving integration.
- **Never** merge an integration branch into the default branch.
- **Always** produce validation evidence in the Linear issue comments.

## Commands

```bash
# 1. Merge dependencies before implementation
# Usage: ./.agents/skills/integration-manager/scripts/merge_dependencies.sh <branch1> <branch2> ...
./.agents/skills/integration-manager/scripts/merge_dependencies.sh <branch1> <branch2> ...

# 2. Execute global validation
./.agents/skills/integration-manager/scripts/run_validation.sh
```

