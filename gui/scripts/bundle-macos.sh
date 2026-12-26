#!/usr/bin/env bash
# Build Lanslice.app (macOS) with Info.plist and the real app icon so Dock,
# Cmd+Tab, Finder and the window switcher show "Lanslice" instead of a bare
# "exec" binary. Usage: bash gui/scripts/bundle-macos.sh [--debug] [--no-open]
set -euo pipefail

# Derive the numeric macOS bundle version fields from a SemVer string.
# Sets MACOS_SHORT_VERSION (X.Y.Z) and MACOS_BUNDLE_VERSION (X.Y.Z plus
# Apple's pre-release form: alpha.N -> aN, beta.N -> bN, rc.N -> fcN).
# Fails on an unsupported pre-release suffix.
derive_macos_versions() {
  local full="$1"
  local re='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-([0-9A-Za-z.-]+))?(\+[0-9A-Za-z.-]+)?$'
  if [[ ! "$full" =~ $re ]]; then
    echo "unsupported version '$full' (expected SemVer, e.g. 0.2.0-alpha.10)" >&2
    return 1
  fi
  MACOS_SHORT_VERSION="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}.${BASH_REMATCH[3]}"
  local pre="${BASH_REMATCH[5]}"
  MACOS_BUNDLE_VERSION="$MACOS_SHORT_VERSION"
  if [[ -n "$pre" ]]; then
    if [[ ! "$pre" =~ ^(alpha|beta|rc)\.([1-9][0-9]*)$ ]]; then
      echo "unsupported pre-release suffix '$pre' in version '$full' (expected -alpha.N, -beta.N, or -rc.N)" >&2
      return 1
    fi
    local kind="${BASH_REMATCH[1]}"
    local num="${BASH_REMATCH[2]}"
    local tag
    case "$kind" in
      alpha) tag=a ;;
      beta) tag=b ;;
      rc) tag="fc" ;;
    esac
    MACOS_BUNDLE_VERSION="${MACOS_SHORT_VERSION}${tag}${num}"
  fi
}

# Ad-hoc by default. With LANSLICE_SIGN_IDENTITY set to a "Developer ID
# Application" identity, sign the way notarization requires.
sign() {
  local identity="${LANSLICE_SIGN_IDENTITY:--}"
  local flags=(--force --sign "$identity")
  if [[ "$identity" != "-" ]]; then
    flags+=(--options runtime --timestamp)
  fi
  codesign "${flags[@]}" "$@"
}

main() {
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

PROFILE="release"
OPEN_APP=1
for arg in "$@"; do
  case "$arg" in
    --debug) PROFILE="debug" ;;
    --no-open) OPEN_APP=0 ;;
    -h|--help)
      echo "Usage: bash gui/scripts/bundle-macos.sh [--debug] [--no-open]"
      exit 0
      ;;
    *)
      echo "unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${PROTOC:-}" ]]; then
  if command -v protoc >/dev/null 2>&1; then
    PROTOC="$(command -v protoc)"
  elif [[ -x /opt/homebrew/bin/protoc ]]; then
    PROTOC=/opt/homebrew/bin/protoc
  fi
fi
if [[ -n "${PROTOC:-}" ]]; then
  export PROTOC
fi

if [[ "$PROFILE" == "release" ]]; then
  BUILD_FLAGS=(--release --locked)
else
  BUILD_FLAGS=(--locked)
fi

echo "Building lanslice-gui ($PROFILE)…"
CARGO_TARGET_DIR=target cargo build "${BUILD_FLAGS[@]}" -p lanslice-gui
BIN="target/$PROFILE/lanslice-gui"
if [[ ! -x "$BIN" ]]; then
  echo "missing $BIN after build" >&2
  exit 1
fi

ICON="gui/icon.icns"
ICON_SVG="gui/icon.svg"
if [[ ! -f "$ICON" || "$ICON_SVG" -nt "$ICON" ]]; then
  echo "Generating gui/icon.icns from $ICON_SVG..."
  TMP="$(mktemp -d "${TMPDIR:-/tmp}/lanslice-icon.XXXXXX")"
  trap 'rm -rf "$TMP"' EXIT
  # qlmanage renders SVG on an opaque white 64px-padded canvas; render through
  # AppKit instead so the icon is full-size and transparent outside the mark.
  swift gui/scripts/render-svg.swift "$ICON_SVG" "$TMP/icon-1024.png" 1024
  mkdir -p "$TMP/Lanslice.iconset"
  for s in 16 32 128 256 512; do
    sips -z "$s" "$s" "$TMP/icon-1024.png" --out "$TMP/Lanslice.iconset/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z "$d" "$d" "$TMP/icon-1024.png" --out "$TMP/Lanslice.iconset/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns "$TMP/Lanslice.iconset" -o "$ICON"
fi

VERSION="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' gui/Cargo.toml | head -1)"
VERSION="${VERSION:-0.2.0-alpha.10}"
if ! derive_macos_versions "$VERSION"; then
  echo "cannot derive macOS bundle version from '$VERSION'" >&2
  exit 1
fi
APP="$REPO_ROOT/dist/Lanslice.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
install -m 755 "$BIN" "$APP/Contents/MacOS/Lanslice"
cp "$ICON" "$APP/Contents/Resources/icon.icns"
cp LICENSE THIRD_PARTY.md THIRD_PARTY_LICENSES.txt "$APP/Contents/Resources/"
printf 'APPL????' > "$APP/Contents/PkgInfo"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Lanslice</string>
  <!-- Lets the sandboxed Share extension open any file with the app. Rank None
       keeps Lanslice out of "Open With" and never makes it a default app. -->
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>File</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>None</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.item</string>
      </array>
    </dict>
  </array>
  <key>CFBundleExecutable</key>
  <string>Lanslice</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>dev.lanslice.gui</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Lanslice</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${MACOS_SHORT_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${MACOS_BUNDLE_VERSION}</string>
  <key>LansliceVersion</key>
  <string>${VERSION}</string>
  <key>LSAppNapIsDisabled</key>
  <true/>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSBluetoothAlwaysUsageDescription</key>
  <string>Lanslice uses Bluetooth to find nearby Android devices for Quick Share.</string>
  <key>NSBluetoothPeripheralUsageDescription</key>
  <string>Lanslice uses Bluetooth to find nearby Android devices for Quick Share.</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>lanslice contributors · GPL-3.0-only</string>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Lanslice shares folders and discovers nearby Quick Share devices on your local network.</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
PLIST

# Share menu extension: a small sandboxed helper that opens files with the app.
EXT_SRC="gui/share-extension"
EXT="$APP/Contents/PlugIns/LansliceShare.appex"
echo "Building the Share menu extension…"
mkdir -p "$EXT/Contents/MacOS" "$EXT/Contents/Resources"
swiftc -O -parse-as-library -application-extension \
  -module-name LansliceShare -target "$(uname -m)-apple-macos13.0" \
  -Xlinker -e -Xlinker _NSExtensionMain \
  -o "$EXT/Contents/MacOS/LansliceShare" "$EXT_SRC/ShareExtension.swift"
cp "$ICON" "$EXT/Contents/Resources/icon.icns"
sed -e "s/@BUNDLE_ID@/dev.lanslice.gui/" \
  -e "s/@SHORT_VERSION@/${MACOS_SHORT_VERSION}/" \
  -e "s/@BUNDLE_VERSION@/${MACOS_BUNDLE_VERSION}/" \
  "$EXT_SRC/Info.plist.in" > "$EXT/Contents/Info.plist"

plutil -lint "$APP/Contents/Info.plist" "$EXT/Contents/Info.plist" >/dev/null

# The Control Center tile needs Xcode, not just the command line tools. The app
# works without it, so a missing or older Xcode only leaves the tile out.
CONTROL_STATUS=0
bash gui/scripts/build-control-extension.sh "$APP" dev.lanslice.gui \
  "$MACOS_SHORT_VERSION" "$MACOS_BUNDLE_VERSION" || CONTROL_STATUS=$?
if [[ "$CONTROL_STATUS" == "3" && -n "${LANSLICE_REQUIRE_TILE:-}" ]]; then
  exit 3
elif [[ "$CONTROL_STATUS" == "3" ]]; then
  echo "WARNING: built without the Control Center tile (see above)." >&2
elif [[ "$CONTROL_STATUS" != "0" ]]; then
  exit "$CONTROL_STATUS"
else
  sign "$APP/Contents/MacOS/lanslice-tile-reload"
  sign --entitlements gui/control-extension/entitlements.plist \
    "$APP/Contents/PlugIns/LansliceControl.appex"
fi
# Sign inside out: macOS only loads the extension with its own entitlements, so
# the outer signature must not use --deep.
sign --entitlements "$EXT_SRC/entitlements.plist" "$EXT"
sign "$APP"
codesign --verify --deep --strict "$APP"
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
# Only register a build that is about to run: a registered copy in dist/ would
# compete with the installed app for the Share menu.
if [[ "$OPEN_APP" == "1" && -x "$LSREGISTER" ]]; then
  "$LSREGISTER" -f "$APP" >/dev/null 2>&1 || true
fi

echo "Built $APP"
if [[ "$OPEN_APP" == "1" ]]; then
  open "$APP"
fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
