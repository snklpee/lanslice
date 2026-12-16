#!/usr/bin/env bash
# Headless verification for lanslice-gui (no window, no dialogs, no network).
# Usage: from repo root, after `cargo build -p lanslice-gui`:
#   bash gui/scripts/verify.sh [OUT_DIR]
set -euo pipefail
OUT_DIR="${1:-${TMPDIR:-/tmp}/lanslice-gui-snapshots}"
mkdir -p "$OUT_DIR"
BIN="./target/debug/lanslice-gui"
test -x "$BIN" || { echo "missing $BIN" >&2; exit 1; }

run() {
  if command -v timeout >/dev/null 2>&1; then
    timeout 60 "$@"
  else
    "$@"
  fi
}

"$BIN" --list-scenes

for scene in idle sharing send; do
  run "$BIN" --snap "$OUT_DIR/gui-$scene.png" --scene "$scene" --at 0.6 --settle
  file "$OUT_DIR/gui-$scene.png"
  ls -l "$OUT_DIR/gui-$scene.png"
  run "$BIN" --tree "$OUT_DIR/gui-$scene-tree.json" --scene "$scene" --at 0.6 --settle \
    || echo "tree failed for $scene"
done

# Taller viewports show the Quick Share send card (below the fold at 820pt).
for scene in sharing send; do
  run "$BIN" --snap "$OUT_DIR/gui-$scene-tall.png" --scene "$scene" \
    --at 0.6 --settle --size 1080x1600
  file "$OUT_DIR/gui-$scene-tall.png"
done

# Safe in-memory script smoke (focuses a text field only; no dialogs/servers).
run "$BIN" --snap "$OUT_DIR/gui-smoke.png" --scene sharing \
  --script gui/scripts/smoke.json --at 0.6 --settle
file "$OUT_DIR/gui-smoke.png"
