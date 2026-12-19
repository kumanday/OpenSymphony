#!/usr/bin/env bash
# merge_dependencies.sh - Merge sub-task branches into the current branch.
# Merges branches sequentially, committing after each successful merge.
# Fails explicitly if any branch is missing or a merge conflict occurs.
# Leaves the workspace in a clean state on failure.
set -euo pipefail

if [ $# -eq 0 ]; then
  echo "Usage: merge_dependencies.sh <branch1> <branch2> ..."
  exit 1
fi

# Check for pre-existing uncommitted changes that could be destroyed
if ! git diff --quiet || ! git diff --cached --quiet; then
  echo "Warning: workspace has uncommitted changes." >&2
  echo "These changes will be preserved; merge may fail if they conflict." >&2
fi

for branch in "$@"; do
  echo "Merging branch: $branch"

  # Fetch latest remote refs for this branch
  git fetch origin "$branch" 2>/dev/null || true

  # Verify branch exists remotely
  if ! git show-ref --verify --quiet "refs/remotes/origin/$branch"; then
    echo "Error: Branch origin/$branch does not exist." >&2
    exit 1
  fi

  # Check if branch is already merged
  if git merge-base --is-ancestor "origin/$branch" HEAD; then
    echo "Branch $branch is already integrated. Skipping."
    continue
  fi

  # Attempt merge without commit first to detect conflicts
  if ! git merge --no-commit --no-ff "origin/$branch" 2>/dev/null; then
    echo "Conflict detected merging $branch." >&2
    git merge --abort 2>/dev/null || true
    echo "Aborted merge of $branch. Workspace restored to pre-merge state." >&2
    exit 1
  fi

  # Commit the merge (avoid editor by using -m)
  # Allow empty commits if the merge didn't result in changes
  if git commit -m "Merge dependency: $branch" --allow-empty >/dev/null 2>&1; then
      echo "Merged $branch successfully."
  else
    echo "Error: Failed to commit merge of $branch." >&2
    git merge --abort 2>/dev/null || true
    exit 1
  fi
done

echo "All dependencies processed successfully."
