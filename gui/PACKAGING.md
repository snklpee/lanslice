# Packaging `lanslice-gui` as a macOS `.app`

## 1. Build and open (implemented)

From the repo root:

```sh
bash gui/scripts/bundle-macos.sh            # release build, signs and opens dist/Lanslice.app
bash gui/scripts/bundle-macos.sh --no-open  # build only
bash gui/scripts/bundle-macos.sh --debug    # unoptimized debug build
```

The script builds `lanslice-gui` (release by default), renders
`web/assets/favicon.svg` into `gui/icon.icns` if it is missing (the generated
icns is checked in), writes the bundle, ad-hoc signs it with
`codesign --force --deep --sign -`, registers it with LaunchServices, and
opens `dist/Lanslice.app` unless `--no-open` is passed. Requires `protoc` in
`PATH` (or `/opt/homebrew/bin/protoc`) for the pinned `rqs_lib` build.

Why bundle: running `target/debug/lanslice-gui` or `target/release/lanslice-gui`
directly gives macOS no `Info.plist` or icon, so the Dock/Cmd+Tab/window
switcher shows the generic Unix-executable **`exec`** icon and name. Launching
the bundle shows **Lanslice** with `icon.icns` and the proper bundle identifier
`dev.lanslice.gui`.

`gui/rune.toml` mirrors the same bundle metadata for Rune's own bundler
(`cd gui && rune bundle` from a Rune CLI checkout); the shell script is the
zero-extra-tool path and is the one used locally.

## 2. Bundle layout and Info.plist

```
dist/Lanslice.app/Contents/
  Info.plist
  PkgInfo                 # APPL????
  MacOS/Lanslice
  Resources/icon.icns
  _CodeSignature/
```

`Info.plist` keys written by the script:

- `CFBundleDisplayName` / `CFBundleName`: `Lanslice`
- `CFBundleExecutable`: `Lanslice` (renamed from the cargo binary so even the process name is polished)
- `CFBundleIdentifier`: `dev.lanslice.gui`
- `CFBundleIconFile`: `icon.icns`
- `CFBundleShortVersionString` / `CFBundleVersion`: `gui/Cargo.toml` version
- `CFBundlePackageType=APPL`, `CFBundleInfoDictionaryVersion=6.0`,
  `CFBundleDevelopmentRegion=en`
- `LSMinimumSystemVersion=13.0`, `LSApplicationCategoryType=public.app-category.utilities`
- `NSHighResolutionCapable=true`, `NSSupportsAutomaticGraphicsSwitching=true`
- `NSLocalNetworkUsageDescription`: required for the macOS 15+ local-network
  prompt (mDNS via `rqs_lib`/`mdns-sd`). `NSBonjourServices`
  (`_FC9F5ED42C8A._tcp`) is not needed: `mdns-sd` uses raw multicast, not
  Bonjour APIs.
- `NSHumanReadableCopyright`

For distribution, sign with a `Developer ID Application` identity using
hardened runtime and a secure timestamp, then notarize and staple. Those steps
are not automated yet; the local script only does ad-hoc signing, so another
Mac will need right-click → Open (or `xattr -dr com.apple.quarantine`) unless a
notarized release bundle is produced.

## 3. Icon

- Source artwork: `web/assets/favicon.svg` (dark rounded square, cream disk,
  orange centre).
- Checked-in bundle icon: `gui/icon.icns` (75 KB, generated from the SVG at
  1024 px through `qlmanage`, `sips`, and `iconutil`).
- Regenerate if the SVG changes: delete `gui/icon.icns` and run
  `bash gui/scripts/bundle-macos.sh --no-open`; the script rebuilds it.

## 4. Verify

```sh
plutil -lint dist/Lanslice.app/Contents/Info.plist
codesign --verify --deep --strict --verbose=2 dist/Lanslice.app
open dist/Lanslice.app
```

`lsappinfo info -only name,bundleID,bundlePath $(pgrep -f 'Lanslice.app/Contents/MacOS/Lanslice')`
should report `Lanslice`, `dev.lanslice.gui`, and the app bundle path.

Settings live at `~/Library/Application Support/lanslice/gui-settings.json`.
The app menu (bold **Lanslice** menu) exposes **Settings…** (`⌘,`) directly
under About; the header shows only the status chip and guide `?`.

## 5. Limitations

- Local script uses ad-hoc signing; notarization/DMG creation are not yet
  automated and `release.yml` still ships only CLI binaries.
- Finder / Explorer context-menu integration (see `../ROADMAP.md`) requires a
  real signed Finder/Share extension or Windows/Linux shell extension and is
  not part of this bundle yet.
- Local-network permission prompts and real-phone Quick Share transfers have
  not been verified end-to-end on this machine.
