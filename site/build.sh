#!/usr/bin/env bash
# Assemble the website into _site. Usage: site/build.sh [RELEASED_VERSION]
# Without a version, download links go to the releases page.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
VERSION="${1:-}"
REPO="https://github.com/snklpee/lanslice"
if [[ -n "$VERSION" ]]; then
  [[ "$VERSION" =~ ^[0-9A-Za-z.-]+$ ]] || { echo "unexpected version: $VERSION" >&2; exit 1; }
  FILES="$REPO/releases/download/v$VERSION"
  ARM="$FILES/Lanslice-$VERSION-arm64.dmg"
  INTEL="$FILES/Lanslice-$VERSION-x86_64.dmg"
  LABEL="$VERSION, pre-release"
  [[ "$VERSION" == *-* ]] || LABEL="$VERSION"
else
  ARM="$REPO/releases" INTEL="$REPO/releases" LABEL="see releases"
fi
rm -rf _site
mkdir -p _site/fonts
cp -R site/img site/favicon.svg site/site.css _site/
cp web/assets/fonts/*.woff2 web/assets/fonts/*OFL.txt _site/fonts/
for page in site/*.html; do
  sed -e "s|@ARM@|$ARM|g" -e "s|@INTEL@|$INTEL|g" -e "s|@LABEL@|$LABEL|g" "$page" \
    > "_site/$(basename "$page")"
done
if grep -rn '@[A-Z]*@' _site/*.html; then echo "unfilled placeholder" >&2; exit 1; fi
echo "Built _site ($LABEL)"
