# Packaging `lanslice-gui` as a macOS `.app`

Verified against Rune rev `631845a6` source (`crates/rune-cli/src/bundle/`, `scripts/mac-app.md`).

## 1. Recommended: `rune bundle`

`rune` is not installed. Build the CLI from the pinned Rune revision:

```sh
git clone https://github.com/anomalyco/rune /tmp/rune
git -C /tmp/rune checkout 631845a64340073d0e45659867c8673816e50579
cargo install --path /tmp/rune/crates/rune-cli
```

Create `gui/rune.toml` (paths relative to `gui/`; precedence: Cargo metadata < `rune.toml` < CLI):

```toml
[bundle]
package = "lanslice-gui"
bin = "lanslice-gui"
name = "Lanslice"
id = "dev.lanslice.gui"
icon = "icon.icns"
category = "public.app-category.utilities"
min_macos = "13.0"
out_dir = "../dist"
formats = ["app"]
copyright = "lanslice contributors"

[bundle.usage]
NSLocalNetworkUsageDescription = "Lanslice shares folders and discovers nearby Quick Share devices on your local network."
```

Then run `cd gui && rune bundle` (`--dry-run --json` to inspect). Output: `dist/lanslice-gui.app`. Rune runs `cargo build --release -p lanslice-gui`, writes `Contents/{Info.plist,PkgInfo,MacOS/lanslice-gui,Resources/icon.icns}`, ad-hoc signs (`codesign --force --deep --sign -`) on macOS, and emits `dist/lanslice-gui.bundle.json`.

Manual fallback: `cargo build --release -p lanslice-gui`, copy `target/release/lanslice-gui` into `Contents/MacOS/`, write `Info.plist`, `codesign --force --deep --sign - dist/lanslice-gui.app`. Fonts are `include_bytes!`-embedded; only the icon is a resource.

## 2. Info.plist keys

`rune bundle` emits `CFBundleIdentifier` (`dev.lanslice.gui`), `CFBundleExecutable` (`lanslice-gui`), `CFBundleName`/`CFBundleDisplayName`, `CFBundleShortVersionString`/`CFBundleVersion` (`0.1.0`), `LSMinimumSystemVersion` (`13.0`, Rune's minimum), `CFBundlePackageType=APPL`, `NSHighResolutionCapable`, `NSSupportsAutomaticGraphicsSwitching`, `CFBundleIconFile=icon.icns`, `LSApplicationCategoryType`, `NSHumanReadableCopyright`, and each `[bundle.usage]` string.

`NSLocalNetworkUsageDescription` is required for the macOS 15+ local-network prompt (mDNS via `rqs_lib`/`mdns-sd`). `NSBonjourServices` (`_FC9F5ED42C8A._tcp`) is **not** needed: `mdns-sd` uses raw multicast, not Bonjour APIs, and `rune bundle` only writes string values. If you later add Bonjour APIs, inject the array via `PlistBuddy` and re-sign.

For distribution, pass `--sign-identity "Developer ID Application: …" --notarize` with `APPLE_NOTARY_PROFILE` (or `APPLE_NOTARY_KEY`/`_KEY_ID`/`_ISSUER_ID`); Rune adds `--options runtime --timestamp` and runs `notarytool` + `stapler`. Ad-hoc bundles hit Gatekeeper on other Macs (right-click → Open or `xattr -dr com.apple.quarantine`).

## 3. Icon

Render the 64px SVG at 1024px (don't rely on `sips` reading SVG):

```sh
cd web/assets
qlmanage -t -s 1024 -o . favicon.svg && mv favicon.svg.png /tmp/icon1024.png
rm -rf /tmp/lanslice.iconset && mkdir /tmp/lanslice.iconset
for s in 16 32 128 256 512; do
  sips -z $s $s /tmp/icon1024.png --out /tmp/lanslice.iconset/icon_${s}x${s}.png >/dev/null
  d=$((s*2)); sips -z $d $d /tmp/icon1024.png --out /tmp/lanslice.iconset/icon_${s}x${s}@2x.png >/dev/null
done
iconutil -c icns /tmp/lanslice.iconset -o ../../gui/icon.icns
```

Exact iconset filenames matter; extra files make `iconutil` fail. `rune bundle --icon` copies the file verbatim and sets `CFBundleIconFile` to its filename, so pass `.icns`.

## 4. Verify and settings

```sh
plutil -lint dist/lanslice-gui.app/Contents/Info.plist
codesign --verify --deep --strict --verbose=2 dist/lanslice-gui.app
open dist/lanslice-gui.app && sleep 2 && pgrep -fl lanslice-gui
```

Settings live at `~/Library/Application Support/lanslice/gui-settings.json`.

## 5. Limitations (not verified)

I did not build, bundle, install `rune-cli`, or launch the app; `rune bundle` behaviour is read from source. Rune's `scripts/mac-app` is a dev-only installer to `~/Applications` (hardcoded version `0.0.1`, no local-network key). Local-network prompting under ad-hoc signing, notarization, and DMG creation were not tested.
