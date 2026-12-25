#!/usr/bin/env bash
# Print the version. With --check, also fail when the copies of it disagree.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
crate_version() { sed -n 's/^version = "\([^"]*\)".*/\1/p' "$1" | head -n 1; }
version="$(crate_version Cargo.toml)"
echo "$version"
[[ "${1:-}" == "--check" ]] || exit 0
status=0
if [[ "$(crate_version gui/Cargo.toml)" != "$version" ]]; then
  echo "gui/Cargo.toml has another version" >&2
  status=1
fi
for file in README.md SPEC.md gui/scripts/bundle-macos.sh; do
  if ! grep -qF "$version" "$file"; then
    echo "$file does not mention $version" >&2
    status=1
  fi
done
exit "$status"
