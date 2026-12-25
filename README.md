# lanslice

Share a folder with every nearby screen.

One command on your laptop prints a QR code. Any phone, tablet, or other computer
scans it, and gets a small, fast web page for the one folder you chose — browse,
download, and upload. Android phones also see the host in their built-in **Quick
Share** sheet, so they can push files straight in without opening a browser.

No cloud. No account. No app on the phone. Nothing leaves your local network.

> Status: pre-release, `0.2.0-alpha.8` (SemVer: patch fixes, minor compatible
> features; pre-releases use `-alpha.N`, `-beta.N`, `-rc.N`).
> The browser path is built and tested on macOS.
> The Quick Share engine is integrated and its discovery has been verified on this
> machine; end-to-end transfer with a physical Android phone still needs a real
> device test. See [Limitations](#limitations).

## Why this exists

AirDrop does not talk to Android, and Android's Quick Share has no first-class
macOS or CLI story. The existing tools each cover part of the problem:

- **NearDrop** is macOS-only, GUI-only, and receive-only.
- **RQuickShare / Packet / open-quickshare** are GUI apps for Linux.
- **LocalSend** is excellent, but needs the app installed on both ends.
- **qrcp / ezshare / copyparty** move files, but know nothing about Quick Share.

There is no maintained, host-only, CLI-first tool that does *both* a
browser/QR transfer for any device and native Quick Share for Android. That is
the gap `lanslice` fills.

## What it does

- **QR + browser for anything** — iPhone, iPad, Android, Windows, Linux, a smart
  TV. The remote device needs only a browser.
- **Native Quick Share receive** — the host advertises itself over mDNS, so an
  Android phone can send files from the system share sheet.
- **Native Quick Share send** — `lanslice send <files>` lists nearby devices
  automatically. If none are visible (a phone that is not in "Everyone" mode),
  it falls back to a Quick Share QR handshake. While a share is running, the
  browser UI also has a **Send** panel: pick files from the shared folder, pick
  a nearby device, and send with PIN and progress shown in the page.
- **One folder only** — the directory you start it in. Path traversal, symlinks,
  special files, and reserved names are refused.
- **Phone-first UI** — 320 px to desktop, uploads with progress and speed,
  folder uploads, rename-on-collision, read-only mode, live search.
- **Tiny and local** — one Rust binary, no external requests, embedded fonts,
  no CDN, works with no internet at all.

## Install

### macOS 13 or later

Open the Lanslice DMG for your Mac (`arm64` for Apple silicon or `x86_64` for Intel)
and double-click **Lanslice** inside it. It offers to install itself in
Applications (or update the older copy there), then opens the installed app.
Allow Local Network access for nearby devices. If Applications is not writable,
drag **Lanslice** there instead and eject the disk image.

To make the DMG from this checkout with Rust, Xcode command line tools and
`protoc` installed, run `bash gui/scripts/package-macos.sh`. Find it in `dist/`.
The app is ad-hoc signed. Gatekeeper may block downloaded copies because
these builds are not notarized. Prerelease DMGs include the full version in their
name, for example `Lanslice-0.2.0-alpha.8-arm64.dmg`. See the
[packaging guide](gui/PACKAGING.md).

### Windows and Linux

Extract the Windows ZIP and run `lanslice-gui.exe`, or unpack the Linux
tarball and run `./lanslice-gui` from the extracted directory. Both release
archives also include the CLI. These desktop builds are experimental.

### Build the CLI

Requires Rust 1.85+ and `protoc` (for the Quick Share protobuf definitions).

```sh
# macOS
brew install protobuf

# build from a checkout
cargo build --release
./target/release/lanslice --help
```

```sh
# or install the binary
cargo install --path .
```

Linux builds with Bluetooth support require D-Bus. Install `pkg-config` and `libdbus-1-dev` on Ubuntu before building.

## Usage

```sh
# share the current folder (web + QR + Quick Share receive)
lanslice

# share a specific folder and auto-accept Quick Share transfers
lanslice --yes ~/Pictures/camera-roll

# browser only, fixed port, print just the URL
lanslice --url-only --no-quick-share --port 8080 ./inbox

# no uploads, hidden files visible
lanslice --read-only --include-hidden .

# send files to an Android device: nearby devices are listed first,
# and a QR code is shown automatically if none are visible
lanslice send ~/Desktop/report.pdf ~/Desktop/photo.jpg

# non-interactive: pick the first device whose name contains "pixel"
lanslice send --to pixel --wait 60 ./file.zip
```

### Receive options

| Flag | Meaning |
| --- | --- |
| `--name <NAME>` | Quick Share device name (default `lanslice (<hostname>)`) |
| `--yes` | Auto-accept incoming Quick Share transfers |
| `--read-only` | Disable browser uploads and Quick Share receive |
| `--include-hidden` | Serve dotfiles (symlinks are still never served) |
| `--max-upload <SIZE>` | Per-file browser upload cap, e.g. `500MB`, `4GiB` |
| `--port <PORT>` | Web port (default: random free port) |
| `--host <IPV4>` | Override the address put in the QR link |
| `--no-quick-share` | Browser/QR only |
| `--no-qr` | Do not draw the terminal QR code |
| `--url-only` | Print only the URL (for scripts) |
| `--verbose` | Engine debug logs |

### Send options

| Flag | Meaning |
| --- | --- |
| `--to <NAME>` | Pick a discovered device by name substring |
| `--wait <SECONDS>` | Discovery timeout (default 45; `0` waits forever) |
| `--no-qr` | Never show a QR code; only list devices already visible on the LAN |
| `--verbose` | Engine debug logs |

When nearby devices are visible over mDNS they are listed within a couple of
seconds; pick one by number or name (interactive), or let `--to` choose. If no
device appears after 6 seconds and `--no-qr` was not passed, `lanslice` starts a
QR session and draws a QR code; the phone scans it with its camera or Quick
Share scanner, which also works when the phone is not set to "Everyone". In an
interactive terminal, type `r` at the device prompt to show the QR code on
demand.

### Sending from the web page

When Quick Share is active, the share page shows a **Send** card. Tap the send
icon next to any file to stage it, choose **Find nearby devices**, pick a
device, and press **Send**. The page shows the connection PIN (confirm it
matches the phone), live progress, and a cancel button. Files are read from the
shared folder only; traversal, symlinks and hidden files follow the same rules
as downloads.

## Desktop app (Rune)

`lanslice-gui` is an optional native desktop control panel for people who would
rather not use a terminal. It lives in the workspace member `gui/` and is built
with [Rune](https://github.com/anomalyco/rune) (MIT; see
[`THIRD_PARTY.md`](THIRD_PARTY.md)).

What it does:

- **Three tabs** — **Send files** (default), **Share link**, and **Activity**,
  with a header status chip, Settings button, and guide `?` button. On macOS,
  **Settings…** (`⌘,`) is also in the app menu.
- **Always-on Quick Share receiving** — while Lanslice is running (even with the
  window closed) and Quick Share is enabled, the Mac stays visible to Android
  devices on the same network. The default **received-files folder** is
  `~/Downloads/Lanslice`, created and rechecked at startup; change it anytime in
  Settings. Incoming transfers ask for approval with the sender, files and
  matching PIN, unless the current network is added to **Trusted networks** for
  auto-accept. Automatic acceptance is never on by default. The macOS
  **Receiving** menu provides Review Incoming Transfer, Receive via Quick Share,
  Trusted Networks, Open Received Files Folder, and Choose Received Files Folder.
- **File-first Quick Share send** — drop or pick arbitrary files from anywhere
  on disk (up to 200), discover nearby Android devices or show a QR code, pick
  a device, and send. Sending uses the always-on receiver engine (a send-only
  engine is started automatically only if the receiver is unavailable). Transfer
  states show PIN, live progress, cancel, and retry/send-more actions.
- **Share link** — start and stop the browser/QR share session for the folder
  chosen in Settings. While sharing, the tab shows the QR code and URL with
  **Copy link** and **Open in browser**, link/Quick Share status, and a live
  **Folder contents** list with **Reveal** and **Refresh**. Browser uploads and
  Quick Share receives land in the same received-files folder.
- **Activity** — in-memory session analytics: live speed and combined ETA,
  completed files and bytes, average speed, peak observed speed (measured
  1-second throughput, not link capacity), files per second after 10 completed
  files, direction breakdown, a 60-second speed chart, and a newest-first
  history with a two-click reset.
- **Themes and appearance** — choose **Light**, **Dark**, or **Automatic**
  (follow the system appearance) and a theme family: **Cream** (warm palette:
  Cream in light, Midnight in dark) or **Ocean** (cool palette: Ocean in light,
  Ocean Dark in dark), or **Custom**. A custom theme lives in `theme.json`
  beside the settings file (same folder as `gui-settings.json` on macOS, Linux,
  and Windows): it can inherit `base` (`cream` or `ocean`) and override any
  palette colour independently in optional `light` and `dark` sections
  (`colors` keys: `bg`, `card`, `card_border`, `ink`, `text`, `muted`, `accent`,
  `accent_hover`, `accent_dark`, `accent_soft`, `green`, `green_dark`,
  `green_soft`, `red`, `red_soft`, `amber`, `amber_soft`, `blue`, `blue_soft`,
  `code_bg`, `row_bg`, `hover`, `press`, `track`, `shadow`). Settings can create
  a starter `theme.json` or reload it after editing, with the file path and
  format in a tooltip; the starter is checked in as
  [`gui/theme.example.json`](gui/theme.example.json). Explicit Light/Dark modes
  and Automatic mode also match native menus and dialogs.
- **Onboarding and Settings** — a first-run four-step guide (also replayable
  from `?` or ⌘?) and a Settings sheet opened from the header Settings button on every
  platform (and `Lanslice ▸ Settings…` on macOS). Click-through tabs split it
  into **Appearance**, **Share link**, **Quick Share**, **Background** (run in the
  background, start at login, notifications, keep awake), and **Advanced** (port
  and upload limit live under Advanced). Settings save automatically; receive
  settings update when Settings closes, and share-link changes apply next
  start. The settings JSON includes `onboarded`, `theme`, `theme_mode`,
  `run_in_background`, `notifications`, and `keep_awake` (start at login is
  owned by the OS login item) at
  `~/Library/Application Support/lanslice/gui-settings.json` on macOS,
  `$XDG_CONFIG_HOME/lanslice/gui-settings.json` on Linux, or
  `%APPDATA%\lanslice\gui-settings.json` on Windows.
- **Tooltips and shortcuts** — `⌘,` Settings (app menu on macOS), `⌘?` guide, `⌘O` add files,
  `⌘D` find devices, `⌘↩` primary action, `⌘C` copy link, `⌘R` refresh folder
  list, and `Esc` to close dialogs or cancel reset. In read-only mode browser
  uploads and Quick Share are disabled.

### Run in the background

Lanslice keeps sharing while its window is closed. Closing the window hides it
from the Dock and leaves the menu bar icon, Quick Share receive, and any active
share link running. Quit from the menu bar icon (**Quit Lanslice**) or press
`⌘Q` to stop everything. Turn off **Keep running when closed** in Settings →
**Background** if you want closing the window to quit instead.

- **Menu bar icon** — present whenever Lanslice is running. It shows the status
  and offers **Open Lanslice**, **Review Incoming Transfer…**, **Receive via
  Quick Share**, **Start at Login**, **Stop Sharing Link** while sharing,
  **Open Received Files Folder**, **Settings…**, and **Quit Lanslice**.
- **Notifications** — incoming approval requests show the sender, files, size,
  and PIN with **Accept** and **Decline** buttons; clicking the notification
  opens the approval dialog. Only pressing **Accept** accepts; dismissing the
  notification does nothing. Auto-accepted, received, and failed transfers also
  notify. Notifications can be turned off in Settings → **Background**.
- **Transfer card** — a small card in the top-right corner (below the menu bar
  on the display with the pointer) shows incoming requests with **Accept** and
  **Decline** always visible, live progress while receiving, and **Show in
  Finder** when files have arrived. Only an explicit Accept press accepts, and
  Accept is ignored briefly after the card appears or changes request. One card
  shows at a time; system notifications are still saved silently to Notification
  Center. The card follows the Notifications setting.
- **Start at login** — off by default. Toggle it in Settings → **Background**
  or from the menu bar icon. A login launch starts in the background without a
  window or Dock icon.
- **Keep Mac awake while plugged in** — off by default (macOS). Prevents idle
  sleep on AC power while receiving; the display may still sleep.

Limits: a sleeping or lid-closed Mac is invisible to other devices; the Mac and
phone must be on the same network; macOS asks for notification and local
network permission; and because builds are ad-hoc signed, macOS may ask for
those permissions again after an update.

To upgrade: open the new DMG and double-click **Lanslice**. Confirm the update;
the running copy quits and the new one opens. No network is used.

Build and open the macOS app (requires `protoc` in `PATH`; the first build
needs network access to fetch the pinned Rune git dependency). The bundle uses
the real Lanslice icon and name in the Dock, Cmd+Tab and window switcher (the
same `web/assets/favicon.svg` mark rendered in the GUI header, with the padded
macOS version in [`gui/icon.svg`](gui/icon.svg)):

```sh
bash gui/scripts/bundle-macos.sh
```

For development, `cargo run -p lanslice-gui` also works, but a raw binary is
not bundled (so macOS shows the generic `exec` icon in the app switcher) and
is slower than the release app.

Headless UI snapshots for visual checks (`idle`, `send`, `sharing`,
`activity`, `onboarding`, `settings`, `trusted`, `incoming`, `midnight`,
`ocean`; `--list-scenes` lists them, and `bash gui/scripts/verify.sh` renders
them all):

```sh
cargo run -p lanslice-gui -- --snap out.png --scene onboarding --at 0.6 --settle
cargo run -p lanslice-gui -- --snap out.png --scene activity --at 0.6 --settle
```

See [`gui/README.md`](gui/README.md) for details. The GUI is currently verified
on macOS; Linux and Windows are untested. The header is a 44 px integrated
titlebar draggable across the full top band, with the system's window buttons
on macOS; on macOS, files can also be sent from Finder's **Share** menu; the Send
tab's dropzone keeps a visible warm accent fill on hover.

## How it works

```
 phone browser ──HTTP──▶  ┌────────────────────────────┐
                          │  lanslice (host only)      │
 Android Quick Share ───▶ │  • token-scoped web server │ ──▶  shared folder
   (mDNS + TCP)           │  • rqs_lib Quick Share     │
                          └────────────────────────────┘
```

- The web server binds all interfaces on a random port and serves everything
  under a 22-character token path (`/s/<token>/`). Requests without the exact
  token get 404, so the link is unguessable and scannable.
- Uploads are raw-body `PUT`s streamed to disk. Existing names are never
  overwritten: `photo.jpg` becomes `photo (1).jpg`.
- Quick Share uses [`rqs_lib`](https://github.com/asulwer/rquickshare) for the
  UKEY2 handshake, protobuf messages, mDNS advertisement, and the QR discovery
  flow. The receive loop and the web Send panel share one engine instance, so
  the host keeps its single Quick Share name and port whether it is receiving
  from or sending to a phone. If the engine fails to start, `lanslice` warns and
  keeps the web server running (the Send panel is then hidden).
- All responses carry `nosniff`, `no-referrer`, `DENY`, `no-store`, and a strict
  `default-src 'self'` CSP. The frontend is vanilla HTML/CSS/JS with no inline
  scripts or styles and no external requests.

## Security model

This is a sharing tool for networks you trust, and it is honest about that:

- Anyone who has the QR link can read and (unless `--read-only`) write the
  shared folder while `lanslice` is running.
- Traffic is plain HTTP on the LAN. There is no TLS. Do not use it on a network
  you do not trust, and do not share secrets through it.
- Only the chosen directory is exposed. Parent traversal, absolute paths,
  symlinks, and special files are rejected server-side.
- The server stops existing when the process exits. Nothing is left listening.

## Platform support

| Host | Browser/QR | Quick Share receive | Quick Share send | Tested here |
| --- | --- | --- | --- | --- |
| macOS (Apple Silicon) | Yes | Yes (mDNS, no BLE advertising) | Yes (QR) | Yes, browser + discovery |
| macOS (Intel) | Yes | Expected | Expected | No |
| Linux | Yes | Expected (`rqs_lib`) | Expected | No |
| Windows | Yes | Expected (`rqs_lib`, BLE) | Expected | No |
| Android / iOS / iPadOS | Client only | — | — | Needs a browser |

macOS asks for **Local Network** permission the first time it advertises or
listens. Allow it, or discovery/receiving will fail. This macOS build compiles
the Quick Share engine without its BLE/CoreBluetooth feature and uses mDNS +
TCP + QR only, so it does not wait on a Bluetooth permission prompt; Linux and
Windows builds enable the experimental BLE transport. Settings live under
System Settings → Privacy & Security → Local Network; restart the share after
changing it.

## Prior art, checked 2026-12-16

| Project | Platform | Direction | Phone app | Transport | UI | Licence | Activity |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **lanslice** | macOS/Linux/Windows | Send + receive | None | LAN HTTP + Quick Share mDNS/QR | CLI + web | GPL-3.0 | New |
| [NearDrop](https://github.com/grishka/NearDrop) | macOS | Receive + send (QR) | None | mDNS/TCP | GUI | Unlicense | Active, slow (v2.2.2, 2026-09-19) |
| [open-quickshare](https://github.com/ignotusbucius/open-quickshare) | Linux | Send + receive | None | BLE, LAN, Wi-Fi Direct | GUI + D-Bus | GPL-3.0 | Very active, young (v0.21.0, 2026-12-15) |
| [RQuickShare](https://github.com/Martichou/rquickshare) | Linux | Send + receive | None | LAN/mDNS | GUI | GPL-3.0 | Stale (v0.11.5, 2025-02-26) |
| [Packet](https://github.com/nozwock/packet) | Linux | Send + receive | None | LAN/mDNS | GTK4 GUI | GPL-3.0 | Maintained (0.7.3, 2026-10-02) |
| [LocalSend](https://github.com/localsend/localsend) | All | Send + receive | **Both ends** | LAN HTTPS | GUI | Apache-2.0 | Very active (v1.19.1, 2026-12-12) |
| [qrcp](https://github.com/claudiodangelis/qrcp) | CLI, all | Transfer via QR | Browser | LAN HTTP | CLI | MIT | Slow |
| [copyparty](https://github.com/9001/copyparty) | CLI, all | Send + receive | Browser | LAN HTTP | CLI + web | MIT | Very active |
| [Nearby Sharing CLI](https://github.com/nearby-sharing/cli) | .NET CLI | Send only | Both ends | Microsoft Project Rome | CLI | GPL-3.0 | Idle (2026-06-28) |

The browser-only tools already solve "move a file to a phone". None of them also
speak Quick Share, and the Quick Share tools are GUI-first and single-platform.
`lanslice` is the combination: one headless binary, both paths, one folder.

## Limitations

- **No Android device was available** while building this, so phone ↔ host
  transfers are not verified end to end. Discovery, mDNS advertisement, and QR
  rendering were verified locally.
- macOS cannot advertise BLE the way Android does; on macOS the Quick Share path
  is LAN + QR only. There is no BLE wake-up.
- Quick Share "Everyone" mode is no longer permanent on some Android versions
  (it can be a 10-minute window). Contacts/your-devices visibility is not
  available to third-party clients. `lanslice send` uses the QR handshake to
  sidestep this for outbound transfers.
- HTTP only, token in the URL. Treat the QR code as the password.
- No resume for interrupted browser uploads; a failed upload is retried from
  scratch.
- Sending via Quick Share is files-only (no folders). The web Send card sends
  files already in the shared folder; the desktop GUI's file picker and
  `lanslice send <files>` on the CLI can send arbitrary local files.
- The UI is intentionally single-folder. There is no multi-root or user system.
- The desktop GUI (`lanslice-gui`) is unverified on Linux and Windows, and real
  device-to-device Quick Share transfers from the GUI still need a hardware
  test on a physical Android device.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Integration tests in `tests/web_api.rs` run against the real router and cover
token gating, traversal and symlink denial, listing, upload rename/limit/
read-only behaviour, range downloads, headers, and static assets.

## Licence

GPL-3.0-only. The Quick Share engine (`rqs_lib`) is GPL-3.0, so the whole binary
is too. See [`THIRD_PARTY.md`](THIRD_PARTY.md) for attribution and the bundled
font licences.
