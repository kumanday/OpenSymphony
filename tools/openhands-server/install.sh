#!/usr/bin/env bash
set -euo pipefail

# Bootstrap with just Bash and uv, even on a deliberately minimal PATH.
case "${BASH_SOURCE[0]}" in
  */*) parent="${BASH_SOURCE[0]%/*}" ;;
  *) parent=. ;;
esac
SCRIPT_DIR="$(CDPATH= cd -- "${parent:-/}" && pwd -P)"

if ! command -v uv >/dev/null 2>&1; then
  echo "uv is required to install the pinned OpenHands agent-server environment" >&2
  exit 1
fi

if (( $# > 0 )); then
  echo "install.sh does not accept extra arguments." >&2
  echo "It always runs: uv sync --directory <tool-dir> --locked --extra agent-server" >&2
  exit 1
fi

exec uv sync \
  --directory "${SCRIPT_DIR}" \
  --locked \
  --extra agent-server
