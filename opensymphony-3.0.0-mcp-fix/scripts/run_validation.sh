#!/usr/bin/env bash
# run_validation.sh - Execute commands from VALIDATION.md bash blocks.
set -euo pipefail

VALIDATION_FILE="VALIDATION.md"
EVIDENCE_FILE="validation_evidence.log"

if [ ! -f "$VALIDATION_FILE" ]; then
  echo "ERROR: $VALIDATION_FILE not found in workspace root." >&2
  exit 1
fi

# Extract commands inside bash code blocks
# Correctly extract contents between ```bash and ```
commands=$(sed -n '/^```bash$/,/^```$/{
    /^```bash$/d
    /^```$/d
    p
}' "$VALIDATION_FILE")

if [ -z "$commands" ]; then
  echo "No validation commands found in $VALIDATION_FILE." >&2
  exit 1
fi

echo "[integration-manager] Executing validation suite..."
echo "" > "$EVIDENCE_FILE"

while IFS= read -r cmd; do
  # Skip comments and empty lines
  [[ "$cmd" =~ ^[[:space:]]*# ]] && continue
  [[ -z "${cmd// }" ]] && continue

  echo "[integration-manager] Running: $cmd"
  echo "CMD: $cmd" >> "$EVIDENCE_FILE"

  if eval "$cmd" >> "$EVIDENCE_FILE" 2>&1; then
    echo "[integration-manager] OK: $cmd"
  else
    echo "[integration-manager] FAILED: $cmd (exit code $?)" >&2
    echo "RESULT: FAILED" >> "$EVIDENCE_FILE"
    exit 1
  fi

  echo "RESULT: PASSED" >> "$EVIDENCE_FILE"
done <<< "$commands"

echo "[integration-manager] All validation commands passed."
exit 0
