#!/usr/bin/env bash
# Build the Control Center tile into an app bundle, unsigned. Needs Xcode with a
# macOS 26 SDK: the App Intents metadata tool is not in the command line tools.
# Exits with 3 when that Xcode is missing.
# Usage: build-control-extension.sh APP BUNDLE_ID SHORT_VERSION BUNDLE_VERSION
set -euo pipefail
APP="$1" BUNDLE_ID="$2" SHORT_VERSION="$3" BUNDLE_VERSION="$4"
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/../control-extension" && pwd)"

if [[ -z "${DEVELOPER_DIR:-}" ]]; then
  DEVELOPER_DIR="$(xcode-select -p)"
  [[ "$DEVELOPER_DIR" == *.app/* ]] || DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
export DEVELOPER_DIR
SDK_VERSION="$(xcrun --sdk macosx --show-sdk-version 2>/dev/null || echo 0)"
if (( ${SDK_VERSION%%.*} < 26 )) || ! xcrun --find appintentsmetadataprocessor >/dev/null 2>&1; then
  echo "The Control Center tile needs Xcode with a macOS 26 SDK (found SDK: $SDK_VERSION)." >&2
  exit 3
fi
echo "Building the Control Center tile…"
SDK="$(xcrun --sdk macosx --show-sdk-path)"
TARGET="$(uname -m)-apple-macos26.0"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/lanslice-control.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
EXT="$APP/Contents/PlugIns/LansliceControl.appex"
mkdir -p "$EXT/Contents/MacOS" "$EXT/Contents/Resources" "$WORK/meta"

# The compiler records these types' constant values; the metadata tool turns
# them into the description Control Center reads.
echo '["AppIntent","SetValueIntent","AppEnum","AppEntity","EntityQuery","ControlWidget","Widget"]' \
  > "$WORK/protocols.json"
xcrun swiftc -O -wmo -parse-as-library -application-extension \
  -module-name LansliceControl -sdk "$SDK" -target "$TARGET" \
  -Xfrontend -const-gather-protocols-file -Xfrontend "$WORK/protocols.json" \
  -emit-const-values-path "$WORK/LansliceControl.swiftconstvalues" \
  -Xlinker -e -Xlinker _NSExtensionMain \
  -o "$EXT/Contents/MacOS/LansliceControl" "$SRC/ControlExtension.swift"
echo "$SRC/ControlExtension.swift" > "$WORK/sources.txt"
echo "$WORK/LansliceControl.swiftconstvalues" > "$WORK/constvals.txt"
xcrun appintentsmetadataprocessor --output "$WORK/meta" \
  --toolchain-dir "$DEVELOPER_DIR/Toolchains/XcodeDefault.xctoolchain" \
  --module-name LansliceControl --sdk-root "$SDK" \
  --xcode-version "$(xcodebuild -version | awk '/Build/{print $3}')" \
  --platform-family macOS --deployment-target 26.0 --target-triple "$TARGET" \
  --source-file-list "$WORK/sources.txt" \
  --swift-const-vals-list "$WORK/constvals.txt" --force > "$WORK/meta.log" 2>&1 \
  || { cat "$WORK/meta.log" >&2; exit 1; }
if [[ ! -d "$WORK/meta/Metadata.appintents" ]]; then
  cat "$WORK/meta.log" >&2
  echo "no App Intents metadata was produced" >&2
  exit 1
fi
cp -R "$WORK/meta/Metadata.appintents" "$EXT/Contents/Resources/"
xcrun actool "$SRC/Assets.xcassets" --compile "$EXT/Contents/Resources" \
  --platform macosx --minimum-deployment-target 26.0 \
  --output-format human-readable-text > "$WORK/assets.log" 2>&1 \
  || { cat "$WORK/assets.log" >&2; exit 1; }
if [[ ! -f "$EXT/Contents/Resources/Assets.car" ]]; then
  cat "$WORK/assets.log" >&2
  echo "the tile's symbol was not compiled" >&2
  exit 1
fi
cp "$SRC/../icon.icns" "$EXT/Contents/Resources/icon.icns"
sed -e "s/@BUNDLE_ID@/$BUNDLE_ID/" -e "s/@SHORT_VERSION@/$SHORT_VERSION/" \
  -e "s/@BUNDLE_VERSION@/$BUNDLE_VERSION/" "$SRC/Info.plist.in" > "$EXT/Contents/Info.plist"
plutil -lint "$EXT/Contents/Info.plist" >/dev/null

xcrun swiftc -O -parse-as-library -sdk "$SDK" -target "$TARGET" \
  -o "$APP/Contents/MacOS/lanslice-tile-reload" "$SRC/Reload.swift"
