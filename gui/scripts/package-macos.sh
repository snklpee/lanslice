#!/usr/bin/env bash
# Package dist/Lanslice.app as a DMG that installs or updates when double-clicked.
# Usage: bash gui/scripts/package-macos.sh [--skip-build]
#
# By default this builds a release bundle through bundle-macos.sh (without
# opening it), then stages only Lanslice.app, verifies the signature and image,
# and writes dist/Lanslice-<full-semver>-<arch>.dmg (for example
# dist/Lanslice-0.2.0-alpha.9-arm64.dmg), reading LansliceVersion from
# Info.plist. --skip-build reuses an existing dist/Lanslice.app as-is.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

SKIP_BUILD=0
for arg in "$@"; do
  case "$arg" in
    --skip-build) SKIP_BUILD=1 ;;
    -h|--help)
      echo "Usage: bash gui/scripts/package-macos.sh [--skip-build]"
      exit 0
      ;;
    *)
      echo "unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

APP="dist/Lanslice.app"

if [[ "$SKIP_BUILD" == "0" ]]; then
  # Reuse the existing bundle script so the app layout, icon, Info.plist,
  # ad-hoc signature and LaunchServices registration stay identical. Never
  # launch the app while packaging.
  bash gui/scripts/bundle-macos.sh --no-open
fi

if [[ ! -d "$APP" ]]; then
  echo "missing $APP (omit --skip-build to build it)" >&2
  exit 1
fi

if ! VERSION="$(plutil -extract LansliceVersion raw "$APP/Contents/Info.plist" 2>/dev/null)" || [[ -z "$VERSION" ]]; then
  echo "missing LansliceVersion in $APP/Contents/Info.plist (rebuild with gui/scripts/bundle-macos.sh)" >&2
  exit 1
fi
ARCH="$(lipo -archs "$APP/Contents/MacOS/Lanslice")"
[[ "$ARCH" != *" "* ]] || ARCH=universal
DMG="dist/Lanslice-${VERSION}-${ARCH}.dmg"

# Notarization runs only when a notarytool API key is given (gui/PACKAGING.md).
notarize() { # file to submit
  xcrun notarytool submit "$1" --wait \
    --key "$LANSLICE_NOTARY_KEY" --key-id "$LANSLICE_NOTARY_KEY_ID" \
    --issuer "$LANSLICE_NOTARY_ISSUER"
}
if [[ -n "${LANSLICE_NOTARY_KEY:-}" ]]; then
  # The app gets its own ticket, so the installed copy also opens offline.
  ditto -c -k --keepParent "$APP" dist/notarize.zip
  notarize dist/notarize.zip
  rm dist/notarize.zip
  xcrun stapler staple "$APP"
fi

echo "Verifying $APP signature…"
codesign --verify --deep --strict "$APP"

# Stage only what Finder needs: the app itself. Double-clicking it offers to
# install or update the copy in Applications. hdiutil copies this directory
# into the image, so no other dist/ artifacts end up inside.
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/lanslice-dmg.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/Lanslice.app"
codesign --verify --deep --strict "$STAGE/Lanslice.app"

if [[ "$(ls -A "$STAGE")" != "Lanslice.app" ]]; then
  echo "unexpected contents in staged DMG folder" >&2
  exit 1
fi

# Overwrite any previous package for this version/arch; -ov also avoids
# hdiutil's interactive "file exists" prompt.
echo "Creating ${DMG}..."
hdiutil create \
  -volname "Lanslice" \
  -srcfolder "$STAGE" \
  -format UDZO \
  -ov \
  "$DMG" >/dev/null

if [[ -n "${LANSLICE_NOTARY_KEY:-}" ]]; then
  codesign --force --sign "$LANSLICE_SIGN_IDENTITY" --timestamp "$DMG"
  notarize "$DMG"
  xcrun stapler staple "$DMG"
  spctl --assess --type open --context context:primary-signature "$DMG"
fi

echo "Verifying ${DMG}..."
hdiutil verify "$DMG" >/dev/null

echo "Packaged $DMG"
