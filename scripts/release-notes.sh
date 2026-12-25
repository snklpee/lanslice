#!/usr/bin/env bash
# Print a version's section of CHANGELOG.md. Usage: release-notes.sh VERSION
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
notes="$(awk -v v="$1" '
  /^## / { on = index($0, "## " v " ") == 1 || $0 == "## " v; next }
  on' CHANGELOG.md)"
if [[ -z "${notes//[[:space:]]/}" ]]; then
  echo "CHANGELOG.md has no section for $1" >&2
  exit 1
fi
echo "$notes"
