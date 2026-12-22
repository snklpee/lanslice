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

# Normal-size PNG and accessibility tree for every deterministic scene.
for scene in idle send sharing activity onboarding settings trusted incoming midnight ocean; do
  run "$BIN" --snap "$OUT_DIR/gui-$scene.png" --scene "$scene" --at 0.6 --settle
  file "$OUT_DIR/gui-$scene.png"
  ls -l "$OUT_DIR/gui-$scene.png"
  run "$BIN" --tree "$OUT_DIR/gui-$scene-tree.json" --scene "$scene" --at 0.6 --settle \
    || echo "tree failed for $scene"
done

# Taller viewports show the full send panel and Settings sheet without scrolling.
for scene in send sharing activity settings trusted incoming; do
  run "$BIN" --snap "$OUT_DIR/gui-$scene-tall.png" --scene "$scene" \
    --at 0.6 --settle --size 1080x1600
  file "$OUT_DIR/gui-$scene-tall.png"
done

# Safe in-memory script smoke (focuses the device-name field in Settings; no
# dialogs or servers).
run "$BIN" --snap "$OUT_DIR/gui-smoke.png" --scene settings \
  --script gui/scripts/smoke.json --at 0.6 --settle
file "$OUT_DIR/gui-smoke.png"

# Pointer hover and file-drag hover states for the Send dropzone.
run "$BIN" --snap "$OUT_DIR/gui-idle-hover.png" --scene idle \
  --script gui/scripts/hover.json --at 0.6 --settle
file "$OUT_DIR/gui-idle-hover.png"
run "$BIN" --snap "$OUT_DIR/gui-idle-drag-hover.png" --scene idle \
  --script gui/scripts/drag-hover.json --at 0.6 --settle
file "$OUT_DIR/gui-idle-drag-hover.png"

# Native app-menu Settings item (macOS menu bar) opens the same sheet.
run "$BIN" --snap "$OUT_DIR/gui-menu-settings.png" --scene idle \
  --script gui/scripts/menu-settings.json --at 0.6 --settle
file "$OUT_DIR/gui-menu-settings.png"

# Header Settings button opens the same sheet; click-through Settings sections.
run "$BIN" --snap "$OUT_DIR/gui-settings-gear.png" --scene idle \
  --script gui/scripts/gear-settings.json --at 0.6 --settle
file "$OUT_DIR/gui-settings-gear.png"
for section in share quick background advanced; do
  run "$BIN" --snap "$OUT_DIR/gui-settings-$section.png" --scene settings \
    --script "gui/scripts/settings-$section.json" --at 0.6 --settle
  file "$OUT_DIR/gui-settings-$section.png"
done

# Clicking Background shows the start-at-login control.
run "$BIN" --tree "$OUT_DIR/gui-settings-background-tree.json" --scene settings \
  --script gui/scripts/settings-background.json --at 0.6 --settle
grep -q '"key": "toggle-start-at-login"' "$OUT_DIR/gui-settings-background-tree.json" || {
  echo "Background tab did not show start at login" >&2
  exit 1
}

# Both global entry points open Appearance on a fresh launch.
for script in menu-settings gear-settings; do
  run "$BIN" --tree "$OUT_DIR/gui-$script.json" --scene idle \
    --script "gui/scripts/$script.json" --at 0.6 --settle
  grep -q '"key": "theme-mode-picker"' "$OUT_DIR/gui-$script.json" || {
    echo "$script did not open Appearance" >&2
    exit 1
  }
done

# The folder shortcut must land directly on Share link, even in a small window.
run "$BIN" --tree "$OUT_DIR/gui-folder-settings.json" --scene sharing \
  --script gui/scripts/share-folder-settings.json --size 900x640 --at 0.6 --settle
grep -q '"key": "choose-folder"' "$OUT_DIR/gui-folder-settings.json" || {
  echo "Folder shortcut did not open Share link settings" >&2
  exit 1
}

# Exercise the longest status label alongside the Settings button.
for scene in incoming sharing; do
  run "$BIN" --snap "$OUT_DIR/gui-$scene-small.png" --scene "$scene" \
    --size 900x640 --at 0.6 --settle
done
