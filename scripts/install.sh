#!/usr/bin/env bash
# Install the Lanslice desktop app or command-line tool from a published
# GitHub release. Downloads SHA256SUMS from the same release and verifies the
# selected file before installing it. Writes only to user-writable locations
# and never asks for administrator rights.
#
# Usage:
#   installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --app
#   installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --cli
#   bash scripts/install.sh --cli [--dest DIR] [--version VERSION]
set -euo pipefail

REPO="snklpee/lanslice"
RELEASES_API="https://api.github.com/repos/$REPO/releases"
RELEASES_URL="https://github.com/$REPO/releases/download"

usage() {
  cat <<'EOF'
Install the Lanslice desktop app or command-line tool from a published GitHub release.

Usage:
  installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --app
  installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --cli
  bash scripts/install.sh --cli [--dest DIR] [--version VERSION]

Options:
  --app               Install the desktop app. On macOS this verifies the DMG,
                      mounts it and opens Lanslice so its built-in installer
                      offers to put it in Applications. On Linux and Windows
                      (Git Bash) it extracts lanslice-gui to --dest.
  --cli               Install the lanslice command-line program. Its default
                      destination is $HOME/.local/bin.
  --dest DIR          Directory for the CLI or Linux/Windows app binary
                      (default: $HOME/.local/bin). Not used for the macOS app.
  --version VERSION   Published release version or tag (default: the newest
                      published release, including pre-releases).
                      Example: 0.2.0-alpha.9
  -h, --help          Show this help.

The script downloads SHA256SUMS from the same release and stops if the chosen
file is missing from it or its checksum does not match. Shortcuts or shell
startup files are not modified.
EOF
}

die() {
  printf 'install.sh: %s\n' "$*" >&2
  exit 1
}

note() {
  printf '%s\n' "$*"
}

MODE=""
DEST=""
VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --app|app)
      [[ -z "$MODE" || "$MODE" == "app" ]] || die "choose only one of --app or --cli"
      MODE="app"
      ;;
    --cli|cli)
      [[ -z "$MODE" || "$MODE" == "cli" ]] || die "choose only one of --app or --cli"
      MODE="cli"
      ;;
    --dest)
      [[ $# -ge 2 && -n "$2" ]] || die "--dest needs a directory"
      DEST="$2"
      shift
      ;;
    --dest=*)
      DEST="${1#--dest=}"
      [[ -n "$DEST" ]] || die "--dest needs a directory"
      ;;
    --version)
      [[ $# -ge 2 && -n "$2" ]] || die "--version needs a release version"
      VERSION="$2"
      shift
      ;;
    --version=*)
      VERSION="${1#--version=}"
      [[ -n "$VERSION" ]] || die "--version needs a release version"
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1 (try --help)"
      ;;
  esac
  shift
done

if [[ -z "$MODE" ]]; then
  usage >&2
  exit 2
fi

KERNEL="$(uname -s)"
MACHINE="$(uname -m)"
case "$KERNEL" in
  Darwin) OS="macos" ;;
  Linux) OS="linux" ;;
  MINGW*|MSYS*|CYGWIN*) OS="windows" ;;
  *) die "unsupported operating system: $KERNEL" ;;
esac
case "$MACHINE" in
  arm64|aarch64) ARCH="arm64" ;;
  x86_64|amd64) ARCH="x86_64" ;;
  *) die "unsupported architecture: $MACHINE" ;;
esac

if [[ "$OS" == "linux" && "$ARCH" != "x86_64" ]]; then
  die "no published Linux $ARCH build; build from source instead"
fi
if [[ "$OS" == "windows" && "$ARCH" != "x86_64" ]]; then
  die "no published Windows $ARCH build; build from source instead"
fi
if [[ "$MODE" == "app" && "$OS" == "macos" && -n "$DEST" ]]; then
  die "--dest is only for the CLI or the Linux/Windows app; the macOS app uses its built-in installer for Applications"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lanslice-install.XXXXXX")"
MOUNTED=""
KEEP_MOUNT=0
TEMP_BIN=""

cleanup() {
  if [[ -n "$TEMP_BIN" ]]; then
    rm -f "$TEMP_BIN" || true
  fi
  if [[ -n "$MOUNTED" && "$KEEP_MOUNT" == "0" ]]; then
    hdiutil detach "$MOUNTED" -quiet >/dev/null 2>&1 || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

download() {
  local url="$1"
  local output="$2"
  curl -fsSL --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 \
    --connect-timeout 20 -o "$output" "$url" \
    || die "download failed: $url"
}

resolve_version() {
  if [[ -n "$VERSION" ]]; then
    printf '%s' "$VERSION"
    return
  fi
  local json="$WORK/releases.json" tag
  curl -fsSL --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 \
    --connect-timeout 20 \
    -H 'Accept: application/vnd.github+json' \
    -H 'User-Agent: lanslice-install' \
    -o "$json" "$RELEASES_API?per_page=10" \
    || die "could not fetch the list of published releases"
  tag="$(awk '
    match($0, /"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"/) {
      s = substr($0, RSTART, RLENGTH)
      sub(/^"tag_name"[[:space:]]*:[[:space:]]*"/, "", s)
      sub(/"$/, "", s)
      print s
      exit
    }
  ' "$json")"
  [[ -n "$tag" ]] || die "could not find a published release"
  printf '%s' "$tag"
}

verify_sha256() {
  local file="$1"
  local name="$2"
  local manifest="$3"
  local expected actual
  expected="$(awk -v name="$name" '
    ($2 == name || $2 == ("*" name)) && length($1) == 64 && $1 ~ /^[0-9A-Fa-f]+$/ {
      print tolower($1)
      exit
    }
  ' "$manifest")"
  [[ -n "$expected" ]] || die "SHA256SUMS has no valid entry for $name"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file" | awk '{ print $1 }')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file" | awk '{ print $1 }')"
  else
    die "need sha256sum or shasum to verify SHA256SUMS"
  fi
  actual="$(printf '%s' "$actual" | tr 'A-F' 'a-f')"
  [[ "$actual" == "$expected" ]] \
    || die "SHA-256 mismatch for $name (SHA256SUMS has $expected, file has $actual); refusing to install"
  note "Verified $name against SHA256SUMS."
}

install_binary() {
  local source="$1"
  local name="$2"
  local dest="$DEST"
  if [[ -z "$dest" ]]; then
    [[ -n "${HOME:-}" ]] || die "HOME is not set; pass --dest DIR"
    dest="$HOME/.local/bin"
  fi
  case "$dest" in
    "~") dest="$HOME" ;;
    \~/*) dest="$HOME/${dest:2}" ;;
    /*) ;;
    *) dest="$PWD/$dest" ;;
  esac
  [[ "$dest" == "/" ]] || dest="${dest%/}"
  mkdir -p "$dest" 2>/dev/null || die "cannot create destination directory: $dest"
  [[ -w "$dest" ]] || die "destination directory is not writable: $dest (choose another writable --dest)"
  [[ ! -d "$dest/$name" ]] || die "destination is a directory: $dest/$name"
  TEMP_BIN="$(mktemp "$dest/.lanslice-install.XXXXXXXX")" || die "could not create temporary file in $dest"
  cp "$source" "$TEMP_BIN" 2>/dev/null || die "could not write to $dest"
  chmod 0755 "$TEMP_BIN" || die "could not make $dest/$name executable"
  mv -f "$TEMP_BIN" "$dest/$name" || die "could not install $dest/$name"
  TEMP_BIN=""
  INSTALLED="$dest/$name"
  INSTALLED_DIR="$dest"
}

install_mac_app() {
  local cache_dir dmg mount_point app_path
  download "$RELEASES_URL/$TAG/SHA256SUMS" "$WORK/SHA256SUMS"
  download "$RELEASES_URL/$TAG/$ASSET" "$WORK/$ASSET"
  verify_sha256 "$WORK/$ASSET" "$ASSET" "$WORK/SHA256SUMS"

  cache_dir="${XDG_CACHE_HOME:-$HOME/Library/Caches}/lanslice"
  mkdir -p "$cache_dir" 2>/dev/null || die "cannot create cache directory: $cache_dir"
  [[ -w "$cache_dir" ]] || die "cache directory is not writable: $cache_dir"
  dmg="$cache_dir/$ASSET"
  mv -f "$WORK/$ASSET" "$dmg" || die "could not save $dmg"

  hdiutil attach -nobrowse -readonly "$dmg" >"$WORK/attach.txt" \
    || die "could not mount $dmg"
  mount_point="$(awk -F '\t' 'NF >= 3 && $NF ~ /^\/Volumes\// { print $NF }' "$WORK/attach.txt" | tail -n 1)"
  [[ -n "$mount_point" && -d "$mount_point" ]] \
    || die "mounted disk image not found under /Volumes"
  MOUNTED="$mount_point"
  app_path="$mount_point/Lanslice.app"
  [[ -d "$app_path" ]] || die "disk image does not contain Lanslice.app"

  open "$app_path" || die "could not open Lanslice from $mount_point"
  KEEP_MOUNT=1
  note "Opened verified Lanslice from $mount_point."
  note "Follow the app's built-in installer to add or update Lanslice in Applications."
  note "Lanslice ejects the disk image when it finishes; if you cancel, eject Lanslice in Finder."
}

RAW_VERSION="$(resolve_version)"
case "$RAW_VERSION" in
  v*) TAG="$RAW_VERSION" ;;
  *) TAG="v$RAW_VERSION" ;;
esac
VERSION="${TAG#v}"
[[ "$VERSION" =~ ^[0-9A-Za-z][0-9A-Za-z._+-]*$ ]] \
  || die "invalid release version: $RAW_VERSION"

if [[ "$MODE" == "app" && "$OS" == "macos" ]]; then
  case "$ARCH" in
    arm64) ASSET="Lanslice-$VERSION-arm64.dmg" ;;
    x86_64) ASSET="Lanslice-$VERSION-x86_64.dmg" ;;
  esac
  install_mac_app
  exit 0
fi

case "$OS" in
  macos)
    case "$ARCH" in
      arm64) TARGET="aarch64-apple-darwin" ;;
      x86_64) TARGET="x86_64-apple-darwin" ;;
    esac
    EXT="tar.gz"
    ;;
  linux)
    TARGET="x86_64-unknown-linux-gnu"
    EXT="tar.gz"
    ;;
  windows)
    TARGET="x86_64-pc-windows-msvc"
    EXT="zip"
    ;;
esac
ASSET="lanslice-$VERSION-$TARGET.$EXT"

download "$RELEASES_URL/$TAG/SHA256SUMS" "$WORK/SHA256SUMS"
download "$RELEASES_URL/$TAG/$ASSET" "$WORK/$ASSET"
verify_sha256 "$WORK/$ASSET" "$ASSET" "$WORK/SHA256SUMS"

mkdir -p "$WORK/extract"
if [[ "$EXT" == "zip" ]]; then
  command -v unzip >/dev/null 2>&1 || die "unzip is needed to unpack $ASSET"
  unzip -q "$WORK/$ASSET" -d "$WORK/extract" || die "could not unpack $ASSET"
else
  tar -xzf "$WORK/$ASSET" -C "$WORK/extract" || die "could not unpack $ASSET"
fi

if [[ "$MODE" == "app" ]]; then
  BIN_NAME="lanslice-gui"
else
  BIN_NAME="lanslice"
fi
if [[ "$OS" == "windows" ]]; then
  BIN_NAME="$BIN_NAME.exe"
fi
SOURCE="$WORK/extract/lanslice-$VERSION-$TARGET/$BIN_NAME"
[[ -f "$SOURCE" ]] || die "$ASSET did not contain $BIN_NAME"

install_binary "$SOURCE" "$BIN_NAME"
note "Installed $BIN_NAME $VERSION to $INSTALLED"
if [[ "$MODE" == "cli" ]]; then
  case ":$PATH:" in
    *":$INSTALLED_DIR:"*) ;;
    *) note "Add $INSTALLED_DIR to PATH, for example: export PATH=\"$INSTALLED_DIR:\$PATH\"" ;;
  esac
fi
