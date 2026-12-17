# lanslice-gui

Optional native desktop control panel for `lanslice`, built with
[Rune](https://github.com/anomalyco/rune) (MIT, pinned git rev
`631845a64340073d0e45659867c8673816e50579`). The CLI is still the primary
interface; this crate drives the same share session and Quick Share engine.

## Build and run

Requires Rust 1.85+, `protoc` in `PATH` (for the Quick Share protobuf
definitions), and network access on the first build to fetch the pinned Rune git
dependency.

Recommended on macOS — build the release app bundle (real Dock / Cmd+Tab
name and icon, local-network usage string, ad-hoc signed) and open it:

```sh
bash gui/scripts/bundle-macos.sh
```

The bundle is written to `dist/Lanslice.app`; pass `--debug` for an unoptimized
debug build or `--no-open` to only build it. For quick development runs,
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
draggable across its full width, and uses self-drawn circular window controls
(close, minimize, zoom/full screen; 14 px circles with accessible labels and
tooltips) at the leading edge so they stay perfectly round in the band. Next
are the compact `lanslice` logo, the three tabs — **Send files** (default),
**Share link**, and **Activity** — and on the right the status chip and guide
`?` button. On macOS, **Settings…** (`⌘,`) is in the app menu
(**Lanslice ▸ Settings…**); non-macOS builds keep the header gear. The status
chip shows `Approve transfer` (incoming request), `Sharing`, `Sending`,
`Quick Share on`, or `Idle`. There is no permanent settings card or hero; the
active tab owns the window, and Settings, the guide, and incoming-transfer
approval open as modal overlays over a scrim.

### Always-on receiving and approval

While Lanslice is open with Quick Share enabled (and Read-only off), the Mac
automatically advertises as a visible Quick Share device on the local network —
you do not need to start a share link first. The received-files destination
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

On macOS, choose **Lanslice ▸ Settings…** (or press ⌘,); other platforms use
the header gear. It opens a centred modal sheet with auto-saving fields and a
**Done** footer. Receive settings update when Settings closes; while sharing,
the sheet shows an `Applies next start` chip for share-link settings. At the
top of the sheet, the **Appearance** section offers **Cream**, **Midnight**,
**Ocean**, and **Custom** theme tiles, shows the active theme and custom file
path, and has a **Create theme.json** / **Reload theme.json** button. Choosing a
theme recolours the window immediately and saves `GuiSettings.theme`; dark
themes also switch native menus and dialogs to dark appearance. Sections:

- **Appearance:** built-in Cream/Midnight/Ocean themes plus the custom
  `theme.json` file (see [Themes and `theme.json`](#themes-and-themejson)).
- **Share link:** received-files folder (native **Choose folder…** picker;
  default `~/Downloads/Lanslice`, created at startup), port (blank = random
  free port), upload limit per file (blank = unlimited), include hidden files,
  and Read-only (turns off browser uploads and Quick Share).
- **Quick Share:** Quick Share toggle (disabled while Read-only is on, keeping
  the saved preference), device name, and **Trusted networks** (current network
  display, **Add current network**, remove entries; auto-accept applies only
  while connected to a trusted network).

Validation errors (bad port, invalid upload limit, missing folder) are shown
when you press **Start sharing**, not as sheet-field errors.

### Tooltips and shortcuts

Every control tooltip is paired with its dispatched shortcut using Rune's
`.help(...)`, and tooltips appear on hover and keyboard focus. On non-macOS
builds, use `Ctrl` in place of `⌘`.

| Action | Shortcut | Where |
| --- | --- | --- |
| Open Settings | `⌘,` | macOS app menu (`Lanslice ▸ Settings…`); header gear on other platforms |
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

Preferences, including the `onboarded` flag, are saved automatically to the
platform config path and reloaded on launch:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Application Support/lanslice/gui-settings.json` |
| Linux | `$XDG_CONFIG_HOME/lanslice/gui-settings.json` (falls back to `~/.config/...`) |
| Windows | `%APPDATA%\lanslice\gui-settings.json` |

### Themes and `theme.json`

Built-in themes are **Cream** (warm light, default), **Midnight** (warm dark),
and **Ocean** (cool light). The `theme` key in `gui-settings.json` stores
`cream`, `midnight`, `ocean`, `custom`, or a path to a JSON theme file. Dark
themes also set the native window/menu appearance to dark.

**Custom** loads `theme.json` in the same folder as `gui-settings.json`
(`~/Library/Application Support/lanslice/theme.json` on macOS,
`$XDG_CONFIG_HOME/lanslice/theme.json` on Linux, or
`%APPDATA%\lanslice\theme.json` on Windows). In Settings → **Appearance**,
press **Create theme.json** to write the starter file; edit it and press
**Reload theme.json** (or click the Custom tile again) to apply changes without
restarting. The same starter is checked in as
[`theme.example.json`](theme.example.json).

A theme file is JSON:

- `name` (optional): display name shown as `Active: …`.
- `base` (optional): built-in palette to inherit (`cream`, `midnight`, or
  `ocean`; defaults to `cream`). Omitted colours keep the base value.
- `dark` (optional): boolean; defaults to the base palette's light/dark setting.
- `colors` (optional): object overriding any of these palette keys with
  `#rgb`, `#rrggbb`, or `#rrggbbaa` colours:
  `bg`, `card`, `card_border`, `ink`, `text`, `muted`, `accent`,
  `accent_hover`, `accent_dark`, `accent_soft`, `green`, `green_dark`,
  `green_soft`, `red`, `red_soft`, `amber`, `amber_soft`, `blue`, `blue_soft`,
  `code_bg`, `row_bg`, `hover`, `press`, `track`, `shadow`.

Example minimal custom theme (dark forest accents inheriting Midnight):

```json
{
  "name": "Forest",
  "base": "midnight",
  "colors": {
    "bg": "#0D1A12",
    "card": "#14241A",
    "accent": "#5BCF8F",
    "accent_hover": "#78DFA6"
  }
}
```

Unknown keys, an unknown `base`, unreadable JSON, or an invalid colour show a
readable error in Appearance and fall back to Cream until fixed; the selected
theme is preserved so editing the file and reloading restores it.

## Headless snapshots

Render deterministic UI scenes to a PNG (and optional accessibility tree) with
no real dialogs, network, or timers, or run the bundled verification script.
The ten scenes are listed by `--list-scenes` in this order:

- `idle` — empty **Send files** tab, idle header
- `send` — **Send files** with staged files, discovered devices, Quick Share engine active
- `sharing` — active **Share link** tab with QR code, URL, and folder contents
- `activity` — populated **Activity** analytics, chart, and history
- `onboarding` — first-run onboarding at step 1
- `settings` — Settings sheet open over the sharing scene
- `trusted` — Settings sheet with a trusted network entry
- `incoming` — incoming approval modal with sender, files and PIN
- `midnight` — Activity analytics in the warm dark Midnight theme
- `ocean` — Share link active in the cool light Ocean theme

```sh
cargo run -p lanslice-gui -- --list-scenes
cargo run -p lanslice-gui -- --snap out.png --scene onboarding --at 0.6 --settle
bash gui/scripts/verify.sh /tmp/lanslice-gui-snapshots
```

`verify.sh` renders PNG and tree output for all ten scenes at the default
size, tall `1080x1600` PNGs for `send`, `sharing`, `activity`, `settings`,
`trusted`, and `incoming`, runs `gui/scripts/smoke.json` (focuses the
`device-name` field) against the `settings` scene, plus hover, drag-hover and
menu-dispatch checks. All scenes render and were inspected on macOS.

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
- `gui/scripts/bundle-macos.sh` builds an ad-hoc signed local `.app`; CI
  release packaging/notarisation is still a follow-up step, and `release.yml`
  still ships only the CLI binaries.
