#!/usr/bin/env bash
# Write THIRD_PARTY_LICENSES.txt: the licence text of everything the binaries
# contain. Needs cargo-about. Usage: scripts/licenses.sh [--check]
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
OUT=THIRD_PARTY_LICENSES.txt
NEW="$(mktemp)"
trap 'rm -f "$NEW"' EXIT

pkg_dir() { # directory of a package's Cargo.toml
  cargo metadata --locked --format-version 1 |
    python3 -c 'import json,os,sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"]==sys.argv[1]))' "$1"
}
RUNE="$(cd "$(pkg_dir rune)/../.." && pwd)"

{
  echo "Lanslice is licensed GPL-3.0-only (see LICENSE). It contains the works below,"
  echo "each under its own terms. THIRD_PARTY.md has a short overview."
  echo "rqs_lib (https://github.com/asulwer/rquickshare) is GPL-3.0: see LICENSE."
  echo
  cargo about generate --workspace --locked about.hbs 2>/dev/null
  for font in Manrope JetBrainsMono; do
    printf '%s\nFont: %s\n\n' "$(printf '=%.0s' {1..80})" "$font"
    cat "web/assets/fonts/$font-OFL.txt"
    echo
  done
  printf '%s\nNotices shipped with Rune\n\n' "$(printf '=%.0s' {1..80})"
  cat "$RUNE/THIRD_PARTY_NOTICES.md"
} | sed -e 's/[[:space:]]*$//' > "$NEW"

if [[ "${1:-}" == "--check" ]]; then
  diff -q "$NEW" "$OUT" >/dev/null || {
    echo "$OUT is out of date: run scripts/licenses.sh" >&2
    exit 1
  }
else
  cp "$NEW" "$OUT"
  echo "Wrote $OUT"
fi
