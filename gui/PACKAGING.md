# Packaging `lanslice-gui` as a macOS `.app`

## 1. Build and open

From the repo root:

```sh
bash gui/scripts/bundle-macos.sh            # release build, signs and opens dist/Lanslice.app
bash gui/scripts/bundle-macos.sh --no-open  # build only
bash gui/scripts/bundle-macos.sh --debug    # unoptimized debug build
```

To package a DMG (release build, does not open the app):

```sh
bash gui/scripts/package-macos.sh              # build release app, then create dist/Lanslice-<version>-<arch>.dmg
bash gui/scripts/package-macos.sh --skip-build # reuse existing dist/Lanslice.app as-is
```

`package-macos.sh` builds `dist/Lanslice.app` through `bundle-macos.sh --no-open` unless `--skip-build` is passed, verifies its ad-hoc signature, stages only `Lanslice.app`, and writes the compressed image to `dist/Lanslice-<full-version>-<arch>.dmg` (arch from the bundled executable, e.g. `arm64`; for example `dist/Lanslice-0.2.0-alpha.8-arm64.dmg`). Versions follow SemVer (`0.2.0-alpha.8`), and the DMG name takes the full version from the bundle's `LansliceVersion` key. `hdiutil verify` checks the image. Open the DMG in Finder and double-click **Lanslice**: it offers to install itself in Applications, or update an older copy there, then opens the installed app. The app is ad-hoc signed and the DMG is unsigned. Gatekeeper may block downloaded copies (see Limitations).

The bundle script builds `lanslice-gui` (release by default), renders `gui/icon.svg`
into `gui/icon.icns` when the icns is missing or older than the SVG (the
generated icns is checked in), writes the bundle, ad-hoc signs it with
`codesign --sign -` (the Share extension first, with its own entitlements, then
the app; never `--deep`), and unless `--no-open` is passed registers it with
LaunchServices and opens `dist/Lanslice.app`. Requires Apple's command line tools
(`swiftc`) for the Share extension and `protoc` in
`PATH` (or `/opt/homebrew/bin/protoc`) for the pinned `rqs_lib` build.

Why bundle: running `target/debug/lanslice-gui` or `target/release/lanslice-gui`
directly gives macOS no `Info.plist` or icon, so the Dock/Cmd+Tab/window
switcher shows the generic Unix-executable **`exec`** icon and name. Launching
the bundle shows **Lanslice** with `icon.icns` and the proper bundle identifier
`dev.lanslice.gui`.

`gui/rune.toml` mirrors the main bundle metadata, but not the Share extension or
its document types, for Rune's own bundler
(`cd gui && rune bundle` from a Rune CLI checkout); the shell script is the
zero-extra-tool path and is the one used locally.

## 2. Bundle layout and Info.plist

```
dist/Lanslice.app/Contents/
  Info.plist
  PkgInfo                 # APPL????
  MacOS/Lanslice
  PlugIns/LansliceShare.appex   # Share menu, from gui/share-extension/
  PlugIns/LansliceControl.appex # Control Center tile, from gui/control-extension/ (needs Xcode, macOS 26 SDK)
  MacOS/lanslice-tile-reload    # redraws the tile
  Resources/icon.icns
  _CodeSignature/
```

`Info.plist` keys written by the script:

- `CFBundleDisplayName` / `CFBundleName`: `Lanslice`
- `CFBundleExecutable`: `Lanslice` (renamed from the cargo binary so even the process name is polished)
- `CFBundleIdentifier`: `dev.lanslice.gui`
- `CFBundleIconFile`: `icon.icns`
- `CFBundleShortVersionString`: numeric `X.Y.Z` from `gui/Cargo.toml` (e.g. `0.2.0` for `0.2.0-alpha.8`)
- `CFBundleVersion`: Apple's numeric pre-release form (`alpha.N` → `aN`, `beta.N` → `bN`, `rc.N` → `fcN`; no suffix stays plain), e.g. `0.2.0a1`, `0.2.0b3`, `1.0.0fc2`, or `1.0.0`; unsupported suffixes fail the build
- `CFBundleDocumentTypes`: `public.item` as Viewer with rank `None`. macOS only lets the sandboxed extension open files the app claims; the rank keeps Lanslice out of Open With and never makes it a default app
- `LansliceVersion`: full SemVer string from `gui/Cargo.toml` (e.g. `0.2.0-alpha.8`), used for the DMG filename
- `CFBundlePackageType=APPL`, `CFBundleInfoDictionaryVersion=6.0`,
  `CFBundleDevelopmentRegion=en`
- `LSMinimumSystemVersion=13.0`, `LSApplicationCategoryType=public.app-category.utilities`
- `LSAppNapIsDisabled=true`: keeps App Nap from throttling background timers,
  notifications, and the always-on receiver while the window is closed. The
  bundle deliberately does not set `LSUIElement`: the Dock icon is hidden and
  restored at runtime as the window closes and reopens.
- `NSHighResolutionCapable=true`, `NSSupportsAutomaticGraphicsSwitching=true`
- `NSLocalNetworkUsageDescription`: required for the macOS 15+ local-network
  prompt (mDNS via `rqs_lib`/`mdns-sd`). `NSBonjourServices`
  (`_FC9F5ED42C8A._tcp`) is not needed: `mdns-sd` uses raw multicast, not
  Bonjour APIs.
- `NSBluetoothAlwaysUsageDescription` and
  `NSBluetoothPeripheralUsageDescription`: retained for forward compatibility
  if `rqs_lib`'s experimental BLE feature is enabled on macOS. The current
  macOS build compiles `rqs_lib` with `default-features = false` (Linux/Windows
  enable `experimental` via the target-specific dependency), so CoreBluetooth
  is never touched, mDNS/TCP starts immediately, and no Bluetooth prompt can
  block host visibility. Missing keys caused a TCC `SIGABRT` when BLE was
  enabled on macOS.
- `NSHumanReadableCopyright`

**Start at login.** The **Start at login** toggle (Settings → **Background** and
the menu bar menu) registers the main app itself as a macOS login item with
`SMAppService` (`SMAppService.mainAppService`); there is no bundled
`LaunchAgent` or helper. The login item is the only source of truth and is not
written to `gui-settings.json`. Because the login item follows the app's bundle
path, run Lanslice from `/Applications` rather than a build folder or a mounted
DMG, so login launches find the same copy and replacing the app keeps the login
item valid. A login launch opens no window and no Dock icon; the menu bar icon
offers **Open Lanslice**. To upgrade, open the new DMG and double-click
**Lanslice**; confirm, and the app quits the running copy, replaces the one in
Applications and opens the new one.

The local scripts only do ad-hoc signing (`codesign --sign -`).
That is fine for local development on this Mac, but it is not a trusted
distribution signature. For distribution, sign with a `Developer ID
Application` identity using hardened runtime and a secure timestamp, then
notarize and staple the app (and ideally the DMG). Those steps are not
automated yet, so builds packaged here are not suitable for general
distribution.

## 3. Logo and icon

- Canonical logo: `web/assets/favicon.svg` (dark rounded square, cream ring,
  orange wedge and dots). The web brand, the GUI header (`brand-logo`) and the
  app icon all use this same geometry.
- App-icon artifact: `gui/icon.svg` (the logo with macOS Dock padding on a
  transparent 1024×1024 canvas).
- Checked-in bundle icon: `gui/icon.icns` (~164 KB), generated from
  `gui/icon.svg` by `gui/scripts/render-svg.swift` through AppKit (transparent
  background, full-size) plus `sips` and `iconutil`. Do **not** use `qlmanage`
  to rasterize the SVG: it renders the mark at 64 px on an opaque white canvas,
  which produces a tiny white icon in the Dock.
- Regenerate if the SVG changes: delete `gui/icon.icns` or let the bundle
  script notice `gui/icon.svg` is newer, then run
  `bash gui/scripts/bundle-macos.sh --no-open`.

## 4. Verify

```sh
plutil -lint dist/Lanslice.app/Contents/Info.plist
codesign --verify --deep --strict --verbose=2 dist/Lanslice.app
open dist/Lanslice.app
```

`lsappinfo info -only name,bundleID,bundlePath $(pgrep -f 'Lanslice.app/Contents/MacOS/Lanslice')`
should report `Lanslice`, `dev.lanslice.gui`, and the app bundle path.

Settings live at `~/Library/Application Support/lanslice/gui-settings.json`;
custom themes load from `~/Library/Application Support/lanslice/theme.json`
(created on demand by Settings → Appearance → **Create theme.json**, or drop a
JSON file there and press **Reload theme.json**). Built-in Cream/Ocean families
plus Light/Dark/Automatic mode need no file; the custom file's path and JSON
format (optional `name`, `base`, `light`/`dark` sections each with `colors`) are
in the tooltip on the Custom tile and Create/Reload button. The default
received-files folder is `~/Downloads/Lanslice`, created and rechecked at app
startup. Settings is reachable from the in-window header Settings button on every
platform and, on macOS, from the app menu (bold **Lanslice** menu) as
**Settings…** (`⌘,`) directly under About; its click-through tabs are
**Appearance**, **Share link**, **Quick Share**, **Background** (run in the
background, start at login, notifications, keep awake), and **Advanced** (port
and upload limit). A **Receiving** menu offers **Review Incoming Transfer…**,
checkable **Receive via Quick Share**, **Trusted Networks** (Add Current
Network / Manage / entries), **Open Received Files Folder**, and **Choose
Received Files Folder…**. The header shows the system's window buttons (grey
when the window is not focused), the logo/tabs, and the status chip, Quick Share
switch, Settings button, and guide `?` on the right. Closing the window keeps the app
running in the menu bar unless **Keep running when closed** is turned off; `⌘Q`
and the menu bar **Quit Lanslice** always quit. While running, a top-right
transfer card shows **Accept**/**Decline** for incoming requests, live receive
progress, and **Show in Finder** for received files; it follows the
Notifications setting and only an explicit Accept press accepts (with a 600 ms
guard).

## 5. Limitations

- Local scripts use ad-hoc signing and are not notarized. `package-macos.sh`
  creates a DMG, but Developer ID signing, hardened runtime, notarization, and
  stapling are not automated.
  Another Mac will treat the app as untrusted, so a notarized build is required
  before distributing it. Because builds are ad-hoc signed, macOS may ask for
  notification and local network permission again after an update.
- The Share menu entry is off until the user turns it on (macOS default for new
  extensions). Check it with `pluginkit -m -i dev.lanslice.gui.share` (`+` is on).
  Several copies of the app compete for one entry: keep one in Applications.
  Explorer and Linux file managers have no entry yet (see `../ROADMAP.md`).
- Local-network permission prompts and real-phone Quick Share transfers have
  not been verified end-to-end on this machine. If the host is not visible on
  Android, allow **Lanslice** under System Settings → Privacy & Security →
  Local Network, then restart the app/share.
