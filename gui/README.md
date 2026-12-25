# lanslice-gui

Optional native desktop control panel for `lanslice`, built with
[Rune](https://github.com/anomalyco/rune) (MIT, pinned git rev
`631845a64340073d0e45659867c8673816e50579`). The CLI is still the primary
interface; this crate drives the same share session and Quick Share engine.

## Build and run

Requires Rust 1.99+, `protoc` in `PATH` (for the Quick Share protobuf
definitions), and network access on the first build to fetch the pinned Rune git
dependency.

Recommended on macOS — build the release app bundle (real Dock / Cmd+Tab
name and icon, local-network usage string, ad-hoc signed) and open it:

```sh
bash gui/scripts/bundle-macos.sh
```

The bundle is written to `dist/Lanslice.app`; pass `--debug` for an unoptimized
debug build or `--no-open` to only build it. Versions follow SemVer
(`0.2.0-alpha.9` in `gui/Cargo.toml`). The bundle script derives numeric
Info.plist values from the full version: `CFBundleShortVersionString` `0.2.0`,
`CFBundleVersion` `0.2.0a1` (alpha.N → aN, beta.N → bN, rc.N → fcN), and
`LansliceVersion` holds the full string. `package-macos.sh` names the DMG with
the full version, e.g. `dist/Lanslice-0.2.0-alpha.9-arm64.dmg`. For quick development runs,
`cargo run -p lanslice-gui` works, but a raw binary is unoptimized and macOS
shows the generic `exec` icon/name in Cmd+Tab and the Dock. Dependency crates
are optimized even in the dev profile so Quick Share crypto is not painfully
slow, but release is still the fastest.

The GUI is currently verified on macOS only. Linux and Windows are untested.

The bundle includes `NSLocalNetworkUsageDescription` and Bluetooth usage
descriptions for forward compatibility. On macOS `rqs_lib` is compiled without
its experimental BLE feature, so the app starts mDNS/TCP immediately without a
Bluetooth prompt or CoreBluetooth initialization. If the host is not visible on
Android, allow Lanslice in System Settings → Privacy & Security → **Local
Network** and start the share again.

## Using it

The 44 px header is the integrated titlebar: it starts at the top edge, is
draggable across its full width, and holds the window buttons (the system's own
on macOS, self-drawn circles elsewhere). Next are the compact `lanslice` logo, the
three tabs — **Send files** (default), **Share link**, and **Activity** — and on
the right the status chip, the **Quick Share** switch, the Settings button and the
guide `?` button. The switch is disabled while Read-only is on, while a link is
shared, and during a Quick Share transfer. On macOS, **Settings…** (`⌘,`) is also
in the app menu (**Lanslice ▸ Settings…**); the in-window button opens the same
sheet on every platform. The status chip shows `Approve transfer` (incoming
request), `Sharing`, or `Sending`, and is hidden otherwise. There is no permanent
settings card or hero; the active tab owns the window, and Settings, the guide,
and incoming-transfer approval open as modal overlays over a scrim.

### Send from Finder (macOS)

Press **Add Lanslice to Finder's Share menu** on the empty Send files screen, or
turn on **Show in the Share menu** in Settings → Background. macOS keeps new Share
menu entries off until you do. Then right-click files in Finder and choose
**Share… ▸ Lanslice**: the window opens with the files added and starts looking for
devices. Pick a device and press **Send**. Folders can't be sent.

### Always-on receiving and approval

While Lanslice is running with Quick Share enabled (and Read-only off), the Mac
automatically advertises as a visible Quick Share device on the local network —
you do not need to start a share link first, and closing the window keeps it
running. The received-files destination
defaults to `~/Downloads/Lanslice`, is created/rechecked at startup, and can be
changed anytime with **Choose folder…** in Settings or
**Receiving ▸ Choose Received Files Folder…**.

Incoming files are **never auto-accepted by default**. When a phone sends
files, the approval dialog shows the sender, filenames, total size, and the PIN
to compare with the phone; choose **Accept files** or **Decline**. To
auto-accept on a network you control, open Settings → **Trusted networks** and
choose **Add current network** (for example `192.168.0.0/24`), or use
**Receiving ▸ Trusted Networks ▸ Add Current Network**. Transfers from other
networks still ask for approval. The macOS **Receiving** menu also has
**Review Incoming Transfer…** (enabled when a request is waiting),
**Receive via Quick Share** (checked toggle), and **Open Received Files
Folder**.

### Run in the background

With **Keep running when closed** on (Settings → **Background**, default on),
closing the window hides it from the Dock and leaves Lanslice, Quick Share
receive, and any active share link running. Reopen from the menu bar icon
(**Open Lanslice**), Finder, Spotlight, or `open`. **Quit Lanslice** in the menu
bar or `⌘Q` always quits; with it off, closing the window quits too.

- **Menu bar icon** — present whenever the app runs; it carries the status line
  and the same common actions as the macOS menus.
- **Notifications** (default on) — incoming approval requests show the sender,
  files, size, and PIN with **Accept** and **Decline** buttons; clicking the
  notification opens the approval dialog. Only an explicit **Accept** press
  accepts; dismissing it does nothing. Auto-accepted, received, and failed
  transfers also notify; clicking a received notification reveals the
  received-files folder.
- **Transfer card** — a top-right card below the menu bar on the active display
  shows approvals with **Accept** and **Decline** always visible (explicit
  press only, ignored for 600 ms after appearing or switching request), live
  receive progress, and **Show in Finder** for received files. One card at a
  time; notifications still go silently to Notification Center for history.
  The card follows the Notifications setting and does not honour Focus or Do
  Not Disturb.
- **Start at login** (off by default) — uses the OS login item (macOS
  `SMAppService`) as the only source of truth and is not stored in
  `gui-settings.json`. A login launch starts without a window or Dock icon.
- **Keep Mac awake while plugged in** (off by default, macOS only) — prevents
  idle sleep on AC power while receiving is on; the display may still sleep.

Limits: a sleeping or lid-closed Mac is not visible to other devices; the Mac
and phone must be on the same network; macOS asks for notification and local
network permission; and because builds are ad-hoc signed, macOS may ask for
those permissions again after an update.

To upgrade: open the new DMG and double-click **Lanslice**. Confirm the update;
the running copy quits and the new one opens. If the version installed is newer
or the same, the dialog offers to open it or reinstall instead. No network is used.

### Send files

File-first Quick Share: pick arbitrary files from anywhere on disk, then find a
phone or show a QR code. No shared folder or running share link is required.

- **Empty state:** drop files anywhere on the tab or press **Add files…** (or
  ⌘O). You can drop or pick files from different folders and repeat either
  action; files are deduplicated by canonical path, folders are rejected, and a
  batch is capped at 200 files. Duplicate basenames are refused with an inline
  notice.
- **Staged state:** a **Files** card lists the staged files (type badge, name,
  size, remove `×`) beside a **Nearby devices** card. The bottom action bar
  shows the selection summary and **Send n files (size)** until a device is
  selected.
- **Nearby devices:** press **Find nearby devices** to discover Android devices
  on the local network, or **Show QR code** and scan it with the Android camera
  or Quick Share scanner. Select a device from the radio list, then send.
- **Transfer:** the right card becomes the transfer panel with device name,
  status chip, state line, transfer PIN when confirmation is needed, progress
  bar and stats, per-file rows, and **Cancel**. **Send more** clears the staged
  files after a successful send; failures and cancellations offer **Try again**
  or **Done**.
- **Engine lifecycle:** sending and discovery reuse the always-on visible
  receiver. If that receiver is unavailable, finding devices, showing a QR
  code, or sending starts a send-only `QuickSender` fallback which never
  accepts incoming files and stops when the staged list is cleared. Starting a
  link share replaces either engine and cancels any active send transfer.
- **Quick Share off:** if Quick Share is disabled, or Read-only is on, the
  devices card explains why and offers **Open Settings** instead of device
  controls.

### Share link

The only place to start a browser/QR share link. The folder is chosen in
Settings or during onboarding and is also the received-files folder; this tab
has no folder picker and no Start button lives anywhere else. Quick Share
receiving itself stays on even before you start this link.

- **Idle:** shows the configured folder name and `~`-shortened path with
  **Change in Settings**, and **Start sharing** (⌘↩). It notes that Quick Share
  receive is already on and saving incoming files there. With no folder
  configured it offers **Open Settings** instead.
- **Active:** the folder card shows the active folder, a `Sharing` chip, and
  **Stop sharing**. A QR card shows the scan-to-open QR code, URL field, **Copy
  link** (⌘C), and **Open in browser**; a link status card shows interface/IP,
  port, browser/Quick Share mode, read-only state, and warnings such as
  loopback-only links. A full-width **Folder contents** card lists the shared
  folder with **Reveal** and **Refresh folder list** (⌘R) and auto-refreshes
  while sharing.
- Incoming Quick Share files are saved to the shared folder while a link is
  running, with the same approval / trusted-network policy as always-on
  receiving. Read-only turns off both browser uploads and Quick Share.

### Activity

In-memory analytics for transfers since app launch or the last reset. Nothing
is persisted across launches.

- **Live card:** combined active transfer speed over each transfer's trailing
  2 s window (zero when stalled), aggregate ETA when speed and remaining bytes
  are known, and the number/direction/peer of active transfers.
- **Metric cards:** completed files, transferred bytes, average speed and
  files per second (over active transfer time; idle excluded), and **Peak
  observed speed** — the highest aligned 1-second bucket (including active and
  failed traffic; observed throughput, not link capacity). **Files per second**
  appears after at least 10 completed files; **Active transfers** shows the
  current count. Completed totals count only successful finishes; failed and
  cancelled rows still show bytes moved in history.
- **By direction:** browser upload, browser download, Quick Share send, and
  Quick Share receive with counts, bytes, and share-of-bytes bars.
- **Speed chart:** the newest 60 one-second buckets of combined speed, with the
  session peak rate shown above the plot.
- **History:** the newest 50 completed, failed, or cancelled transfers; browser
  rows are per file (named by filename) and Quick Share rows per transfer
  (named by device), with direction, file count/size/duration, status chip, and
  local time.
- **Reset stats** asks for in-place **Confirm reset** before clearing stats,
  history, chart, peak, and timing. Reset never cancels active transfers;
  in-flight rows stay visible and only post-reset bytes count.

### Guided onboarding

First launch shows a four-step guided overlay (`Send files`, `Share a link`,
`Receive from Android`, `Track every transfer`) with step dots, Back/Next,
Skip, and a final **Get started**. Step 2 lets you choose the received-files /
share folder immediately. Completing or skipping sets `onboarded = true` in the settings
file. Replay the guide at any time from the header `?` button or ⌘?; replay
always starts at step 1 and shows **Done** on the final step.

### Settings sheet

Click the header Settings button (or choose **Lanslice ▸ Settings…** on macOS, or press
⌘,). It opens a centred modal sheet with a click-through tab strip — not one
long scroll — and a **Done** footer. Receive settings update when Settings
closes. Link changes take effect next time you start sharing. **Change in Settings**
opens **Share link** directly. Tabs:

- **Appearance:** **Mode** segments **Light**, **Dark**, and **Automatic**
  (follows the system appearance), plus **Theme** tiles **Cream** (warm),
  **Ocean** (cool), and **Custom** (`theme.json`). Tile previews and the
  `Active: {name} · {Light|Dark}` line reflect the effective variant; the
  active line can read Cream, Midnight, Ocean, Ocean Dark, or your custom
  theme name. Selecting a tile recolours the window immediately and persists
  `GuiSettings.theme` / `GuiSettings.theme_mode`; native menus and dialogs follow
  explicit Light/Dark or Automatic mode. The **Create theme.json** /
  **Reload theme.json** button creates or rereads the starter file, and its
  tooltip (also on the Custom tile) carries the file path and schema — the
  visible helper paragraph is gone. See
  [Themes and `theme.json`](#themes-and-themejson).
- **Share link:** received-files folder (native **Choose folder…** picker;
  default `~/Downloads/Lanslice`, created at startup), include hidden files,
  and Read-only (turns off browser uploads and Quick Share).
- **Quick Share:** Quick Share toggle (disabled while Read-only is on, keeping
  the saved preference), device name, and **Trusted networks** (current network
  display, **Add current network**, remove entries; auto-accept applies only
  while connected to a trusted network).
- **Background:** **Keep running when closed** (`toggle-run-in-background`,
  closes the window while keeping Lanslice running), **Start at login**
  (`toggle-start-at-login`, OS login item), **Show in the Share menu**
  (`toggle-share-menu`, macOS app bundle only), **Offer a Control Center tile**
  (`toggle-control-tile`, macOS 26+ app bundle only, on by default; add the tile
  yourself in Control Center), **Notifications** (`toggle-notifications`), and
  **Keep Mac awake while plugged in** (`toggle-keep-awake`, macOS only).
- **Advanced:** browser/QR share-link server limits: **Port** (blank = random
  free port; placeholder `Auto`) and **Upload limit per file** (blank =
  unlimited; placeholder `Unlimited`), with tooltips and the blank-field
  helper.

Validation errors (bad port, invalid upload limit, missing folder) are shown
when you press **Start sharing**, not as sheet-field errors.

### Tooltips and shortcuts

Every control tooltip is paired with its dispatched shortcut using Rune's
`.help(...)`, and tooltips appear on hover and keyboard focus. On non-macOS
builds, use `Ctrl` in place of `⌘`.

| Action | Shortcut | Where |
| --- | --- | --- |
| Open Settings | `⌘,` / header Settings button | Header Settings button on every platform; macOS also has `Lanslice ▸ Settings…` |
| Open the guide | `⌘?` (`Cmd+Shift+/`) | Header, all tabs |
| Add files | `⌘O` | Send files, when not transferring and below 200 files |
| Find nearby devices | `⌘D` | Send files, with staged files and Quick Share available |
| Primary action (Send, or Start/Stop sharing) | `⌘↩` | Send files (with a valid device selection) or Share link |
| Copy link | `⌘C` | Share link while active, when no text field has focus |
| Refresh folder list | `⌘R` | Share link while active |
| Close Settings / dismiss guide / cancel a pending reset | `Esc` | Settings, onboarding, Activity reset confirm |

Page shortcuts are suppressed while Settings or onboarding is open; `⌘↩` never
triggers a hidden action from another tab. Tabs, dialogs, device and file rows,
and the dropzone are keyboard-accessible with arrow-key and Enter/Space
handling.

## Settings file

Preferences, including `onboarded`, `theme`, `theme_mode`,
`run_in_background`, `notifications`, and `keep_awake`, are saved
automatically to the platform config path and reloaded on launch. Start at
login is not stored here; the OS login item is the only source of truth:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Application Support/lanslice/gui-settings.json` |
| Linux | `$XDG_CONFIG_HOME/lanslice/gui-settings.json` (falls back to `~/.config/...`) |
| Windows | `%APPDATA%\lanslice\gui-settings.json` |

### Themes and `theme.json`

Built-in themes are color families with light and dark variants:

| Theme tile | Mode Light | Mode Dark | Summary |
| --- | --- | --- | --- |
| **Cream** | Cream (warm cream + orange accent) | Midnight (warm charcoal + orange accent) | Warm |
| **Ocean** | Ocean (cool blue-grey + teal accent) | Ocean Dark (deep navy + teal accent) | Cool |

The `theme` key in `gui-settings.json` stores `cream`, `ocean`, `custom`, or a
path to a JSON theme file. `theme_mode` stores `light`, `dark`, or `auto`
(default; follows the system appearance). Explicit Light/Dark modes force the
matching palette and native chrome; Automatic follows the system appearance
and keeps native menus/dialogs in system mode. An older saved
`"theme": "midnight"` migrates to `"theme": "cream"` with
`"theme_mode": "dark"` (the Midnight palette). `midnight` is no longer a
separate family id.

**Custom** loads `theme.json` in the same folder as `gui-settings.json`
(`~/Library/Application Support/lanslice/theme.json` on macOS,
`$XDG_CONFIG_HOME/lanslice/theme.json` on Linux, or
`%APPDATA%\lanslice\theme.json` on Windows). In Settings → **Appearance**,
press **Create theme.json** to write the starter file; edit it and press
**Reload theme.json** (or click the Custom tile again) to apply changes without
restarting. The same starter is checked in as
[`theme.example.json`](theme.example.json). The visible path/schema helper was
replaced by a tooltip on the Custom tile and the Create/Reload button.

A theme file is JSON:

- `name` (optional): display name shown as `Active: …`.
- `base` (optional): family to inherit (`cream` or `ocean`; defaults to
  `cream`). Omitted colours keep the family's matching light/dark value.
- `light` / `dark` (optional): sections each containing an optional `colors`
  object. `light.colors` overrides the base's light palette and `dark.colors`
  overrides its dark palette.
- Palette keys accepted in `colors`, with `#rgb`, `#rrggbb`, or `#rrggbbaa`
  colours: `bg`, `card`, `card_border`, `ink`, `text`, `muted`, `accent`,
  `accent_hover`, `accent_dark`, `accent_soft`, `green`, `green_dark`,
  `green_soft`, `red`, `red_soft`, `amber`, `amber_soft`, `blue`, `blue_soft`,
  `code_bg`, `row_bg`, `hover`, `press`, `track`, `shadow`.

Example minimal custom theme (green accents, warm family, separate dark
overrides):

```json
{
  "name": "Forest",
  "base": "cream",
  "light": {
    "colors": {
      "bg": "#F3EEE2",
      "accent": "#2A8A5A",
      "accent_hover": "#3D9E6D"
    }
  },
  "dark": {
    "colors": {
      "bg": "#0D1A12",
      "card": "#14241A",
      "accent": "#5BCF8F",
      "accent_hover": "#78DFA6"
    }
  }
}
```

Older single-palette files (`{ "name": ..., "base": "cream"|"ocean"|"midnight",
"dark": bool, "colors": {...} }`) still load for compatibility: the overrides
apply to the matching variant of their base family. Unknown keys, an unknown
`base`, unreadable JSON, or an invalid colour show a readable error in
Appearance and fall back to Cream until fixed; the stored theme selection is
kept so editing the file and reloading restores it.

## Headless snapshots

Render deterministic UI scenes to a PNG (and optional accessibility tree) with
no real dialogs, network, or timers, or run the bundled verification script.
The ten scenes are listed by `--list-scenes` in this order:

- `idle` — empty **Send files** tab, idle header
- `send` — **Send files** with staged files, discovered devices, Quick Share engine active
- `sharing` — active **Share link** tab with QR code, URL, and folder contents
- `activity` — populated **Activity** analytics, chart, and history
- `onboarding` — first-run onboarding at step 1
- `settings` — Settings sheet open over the sharing scene on the **Appearance** tab
- `trusted` — Settings sheet on the **Quick Share** tab with a trusted network entry
- `incoming` — incoming approval modal with sender, files and PIN
- `midnight` — Activity analytics with Cream family in dark mode (Midnight palette)
- `ocean` — Share link active with Ocean family in light mode

```sh
cargo run -p lanslice-gui -- --list-scenes
cargo run -p lanslice-gui -- --snap out.png --scene onboarding --at 0.6 --settle
bash gui/scripts/verify.sh /tmp/lanslice-gui-snapshots
```

`verify.sh` renders PNG and tree output for all ten scenes at the default
size, tall `1080x1600` PNGs for `send`, `sharing`, `activity`, `settings`,
`trusted`, and `incoming`, runs `gui/scripts/smoke.json` (switches to Quick
Share and focuses the `device-name` field) against the `settings` scene, plus
hover, drag-hover, menu-dispatch, header Settings, and Share link / Quick
Share / Background / Advanced section-tab snapshots. All scenes render and were
inspected on macOS.

Packaging notes for the macOS `.app` bundle live in [`PACKAGING.md`](PACKAGING.md). `gui/scripts/bundle-macos.sh`
builds `dist/Lanslice.app` with `gui/icon.icns`; Finder/Explorer context-menu
plans are in [`../ROADMAP.md`](../ROADMAP.md).

## Limitations and follow-ups

- Real-device Quick Share transfers (send or receive) from the GUI are not yet
  verified on hardware with a physical Android phone.
- The GUI is verified on macOS only; Linux and Windows are untested.
- Headless snapshots render deterministic scenes in memory and do not exercise
  a real window, native file/folder dialogs, drag-and-drop from Finder, or live
  network activity.
- `bash gui/scripts/package-macos.sh` builds an install-and-update DMG: open it
  and double-click **Lanslice** to install or update the copy in Applications.
  The app is ad-hoc signed. Downloaded builds may be blocked by Gatekeeper, and
  macOS may ask for notification and local network permission again after an
  update.
- Background mode is implemented for macOS; other platforms use the same code
  where Rune supports it and are untested.
