# lanslice — product and build spec

> Working name: **lanslice**. Status: implementation spec, 2026-12-16.

## Goal

One command shares a folder with every nearby screen:

- **Any device with a browser** (Android, iOS, iPadOS, Windows, Linux, macOS) scans a QR code,
  opens a token-protected page, browses the shared folder, downloads files, and uploads
  files/folders back.
- **Android with built-in Quick Share** sees the host as a Quick Share device and can send
  files into the same folder from the native share sheet. `lanslice send <files...>` sends files
  from the host to an Android device, using Quick Share's QR handshake to make the phone
  discoverable even when it is not in "Everyone" mode.
- **No cloud, no account, no internet required.** Works on a normal LAN, a phone hotspot, or
  any local network where devices can reach each other.

## Platform targets

- **Immediate:** macOS (Apple Silicon first), native desktop app in a DMG that installs or updates itself plus a separate CLI archive.
- **Architecture:** cross-platform Rust (`web` server is OS-independent; Quick Share engine is
  `asulwer/rquickshare`'s `rqs_lib`, which has Windows/Linux/macOS support). CI builds for
  macOS, Linux and Windows; Windows/Linux are best-effort until tested.
- **Licence:** GPL-3.0 (required by the Quick Share engine dependency). Upstream credits in
  `THIRD_PARTY.md`.

## CLI surface

```
lanslice [OPTIONS] [DIR]                 # receive: web + QR + Quick Share (default DIR: cwd)
lanslice send [OPTIONS] <FILE>...        # send files to an Android Quick Share device
```

Receive options (initial):

- `--name <NAME>` Quick Share device name (default: `lanslice (<hostname>)`)
- `--yes` auto-accept Quick Share transfers (otherwise prompt in terminal)
- `--read-only` disable browser uploads and Quick Share receive
- `--include-hidden` expose dotfiles (default: hidden dotfiles and symlinks are never served)
- `--max-upload <SIZE>` per-file browser upload limit (e.g. `500MB`, `4GiB`; default unlimited)
- `--port <PORT>` web port (default: random free port; Quick Share uses its own random port)
- `--host <IPV4>` override the IP advertised in the QR URL
- `--no-quick-share` browser/QR only
- `--no-qr` do not draw the terminal QR code
- `--url-only` print only the browser URL (for scripts)
- `--verbose` engine debug logs
- `--version`, `--help`

Send options (initial):

- `--to <NAME>` choose a discovered device by case-insensitive name substring (non-interactive)
- `--name <NAME>` device name shown to the phone
- `--wait <SECONDS>` discovery timeout (default 45; 0 = wait forever)
- `--no-qr` never show a QR code; list only devices already visible on the LAN
- `--verbose`

Send discovery: start plain mDNS discovery (`rqs.discovery`) and list nearby
devices as they appear. If no device is visible after 6 seconds and `--no-qr`
was not given, restart discovery with `discovery_with_qr`, draw the QR code and
continue listing devices (including the phone that scans it). Interactive mode
also accepts `r` at the prompt to show the QR code on demand.

### Local automation

The [control protocol](docs/CLI.md) runs over standard input and output. A GUI
can own a child process and issue transfer commands without a network control
port. Keep approval decisions local and bind them to the current request ID.

## Web API contract (v1)

From alpha.10 both desktop and command-line browser links require HTTPS. Generate
a fresh self-signed certificate per session, cover the advertised IP addresses
and display its SHA-256 fingerprint locally. Never downgrade to plaintext.
The link token remains mandatory. See [decision 0009](docs/decisions/0009-https.md).

All routes are under `/s/{token}` where `token` is 22 base64url chars from 16 random bytes.
Requests without the exact token get 404. `/s/{token}` redirects to `/s/{token}/`.

- `GET /s/{token}/` → `web/index.html` (CSP: self only, no inline scripts/styles, no external URLs)
- `GET /s/{token}/assets/{asset}` → `app.css`, `app.js`, `favicon.svg`
- `GET /s/{token}/assets/fonts/{font}` → embedded local font files
- `GET /s/{token}/api/info` →
  ```json
  {"version":"0.2.0-alpha.10","folder":"camera-roll","readOnly":false,"maxUpload":null,
   "includeHidden":false,"quickShare":true,"deviceName":"lanslice (MacBook)","platform":"macos"}
  ```
- `GET /s/{token}/api/list?path=<relative dir>` →
  ```json
  {"path":"photos/2026","folder":"camera-roll",
   "entries":[{"name":"Trip","kind":"dir","size":0,"modified":1765000000000},
              {"name":"IMG_0001.jpg","kind":"file","size":2456789,"modified":1765000000000}],
   "fileCount":1,"dirCount":1,"totalSize":2456789,"truncated":false}
  ```
  - `path` is `""` for root; segments separated by `/`; no leading slash.
  - Dirs first, then files; case-insensitive name order. `modified` is epoch ms or `null`.
  - Only regular files and dirs in the shared tree. No dotfiles unless `includeHidden` (reserved
    `.lanslice-*` names are never exposed), no symlinks, no special files. Listing caps at
    5000 entries and sets `truncated` if more existed.
  - Counts/totalSize describe the immediate entries returned (after cap).
- `PUT /s/{token}/api/upload?path=<relative target path>` →
  - Body is the raw file bytes (not multipart); `Content-Length` optional; streamed to disk.
  - Parent directories are created under the shared root. Files are never overwritten: an
    existing name becomes `name (1).ext`, `name (2).ext`, …
  - Success `201`: `{"path":"photos/IMG (1).jpg","name":"IMG (1).jpg","size":123,"renamed":true}`
  - `403` read-only, `413` max upload exceeded, `400` invalid path/name.
  - Invalid names/segments (empty, `.`, `..`, backslash, control chars, hidden when disallowed,
    reserved `.lanslice-*`, Windows-reserved names on Windows) are rejected.
- `GET /s/{token}/api/download?path=<relative file path>` →
  - Streams file; always `Content-Disposition: attachment`; supports single `Range` requests.
  - Invalid/forbidden path → 400/403/404 JSON `{"error":"..."}`.
- Errors are JSON `{"error":"human-readable message"}` with the appropriate status.
- Quick Share send API (same token gate; all mutation routes return the state object):
  - `GET /s/{token}/api/quick/state` → `{"available":bool,"discovering":bool,"qrUrl":string|null,"devices":[{"id","name","label","kind":"lan"|"qr"|"bluetooth"}],"transfer":null|{...}}`. Without an engine, `available:false` with empty lists and `200`.
  - `POST /s/{token}/api/quick/discover` → start plain mDNS discovery (clears a completed transfer, keeps an active one). `503` if no engine.
  - `POST /s/{token}/api/quick/qr` → restart discovery with a QR session; `qrUrl` is populated.
  - `GET /s/{token}/api/quick/qr.svg` → standalone SVG for the active `qrUrl` (`image/svg+xml`), `404` when no QR is active, `503` without an engine.
  - `POST /s/{token}/api/quick/stop` → stop discovery and clear devices/QR.
  - `POST /s/{token}/api/quick/send` body `{"deviceId":"...","paths":["docs/a.pdf","b.txt"]}` → validate paths (`parse_rel` + `resolve_file`, files only, ≤200 files, no duplicate basenames), then start an outbound transfer to a device from the current discovery list. `400/403/404/409` JSON errors (404 = device no longer listed, 409 = transfer already active), `503` without engine.
  - `POST /s/{token}/api/quick/cancel` → request cancellation of the active transfer (`state:"cancelling"` with a 6 s fallback to `cancelled`).
  - Transfer shape: `{"id","deviceName","label","state":"connecting"|"waiting"|"sending"|"cancelling"|"finished"|"rejected"|"cancelled"|"disconnected"|"failed","done":bool,"ok":bool,"pin":string|null,"files":[{"path","name","size"}],"totalBytes","sentBytes","error":string|null}`. A 120 s inactivity timeout cancels and fails the transfer.
  - The web send API reuses the same `rqs_lib` engine instance as the receive loop (one TCP listener and mDNS advertisement per process); it is absent when `--read-only`, `--no-quick-share`, `--url-only`, or when the engine failed to start.

All responses get: `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
`X-Frame-Options: DENY`, `Cache-Control: no-store`, CSP
`default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`.

## GUI (Rune)

Workspace member `gui/` (`lanslice-gui`, GPL-3.0-only) is an optional native
desktop control panel built on Rune, pinned to git rev
`631845a64340073d0e45659867c8673816e50579` (MIT; see `THIRD_PARTY.md`).

Feature contract (see `gui/REDESIGN.md` for screen copy, states, and scene
definitions):

- **Integrated titlebar, header, and tabs**: the 44 px header starts at y=0
  (no root top padding), spans the full width as a `.window_drag()` band so the
  entire top edge moves the window, and uses `Titlebar::new(44.0)`. macOS shows
  the system's own window buttons, which turn grey when the window is not
  focused. Other platforms use `.controls(false)` with self-drawn circular
  controls (three 14 px circles, 9 px gap; keys `window-close`,
  `window-minimize`, `window-maximize`; disabled when the action is
  unavailable). Then come the compact 24 px mark + `lanslice` wordmark. The rest
  of the header
  vertically centres the three tabs — `Send files` (default), `Share link`, and
  `Activity` — the status chip (`Approve transfer`, `Sharing`, `Sending`,
  hidden otherwise), the Quick Share switch (key `header-quick-share`), Settings
  button (28 px high, key `settings-button`, all platforms), and guide `?`, with 24 px trailing
  padding. Close closes the window (kept running in the background when
  enabled; see Background mode below), minimize minimizes it, and maximize
  enters full screen on macOS (restoring/full-screen toggling) or toggles zoom
  elsewhere. On macOS, Settings is also in the application menu as `Settings…`
  with `⌘,`; the in-window button opens the same sheet everywhere. Active tab
  owns the main surface; no permanent settings card, hero, or footer. Settings
  and onboarding are modal overlays over a themed scrim with focus trapping.
  The Send dropzone uses a warm accent-tinted hover fill, not the
  page-adjacent neutral hover colour.
- **Performance**: browser transfers use 256 KiB download chunks, 1 MiB
  buffered upload writes and `TCP_NODELAY`; Quick Share performance depends on
  the pinned `rqs_lib` transport and the release build.
- **Always-on Quick Share receiving and approval**: while the app runs with
  Quick Share enabled (and not Read-only), the backend keeps a visible
  `QuickReceiver` engine advertising on the LAN, independent of whether a
  browser share link is active. Its destination defaults to
  `~/Downloads/Lanslice`, created/rechecked at startup and configurable as the
  received-files folder in Settings. Incoming transfers are **not** auto-accepted
  by default: `ReceivePolicy::gui` queues a request in `QuickStateView.incoming`
  and the GUI shows a topmost approval dialog with sender, files, total size,
  and PIN plus Decline/Accept files. Auto-accept happens only when the current
  local IPv4 network matches an entry in the persisted `trusted_networks` CIDR
  list (Settings shows the current network and Add current network). The macOS
  `Receiving` menu offers Review Incoming Transfer, Receive via Quick Share,
  Trusted Networks (Add Current Network, Manage, entries), Open Received Files
  Folder, and Choose Received Files Folder. Quitting stops the receiver cleanly;
  with background mode on, closing the window leaves it running (see Background
  mode below). Starting a link share replaces the idle receiver and stopping it
  restores the idle receiver. CLI `--yes` and terminal prompts keep their
  existing behavior.
- **Send files (file-first Quick Share)**: drop or pick arbitrary local files
  from any folders (native multi-select picker, deduplicated by canonical path,
  folders rejected, max 200 files, duplicate basenames refused). Staged files
  are listed beside nearby devices; discover LAN devices or show a QR code,
  select a device, then send. Shows transfer PIN, progress/stats, per-file
  rows, cancel, retry/send-more, and error/notice states. Sending reuses the
  always-on receiver engine; if it is unavailable, finding devices, showing QR,
  or sending starts a send-only `QuickSender` fallback from `src/quick.rs` that
  never accepts incoming files and stops when staging is cleared. Starting a
  link share replaces either engine and cancels any active send.
- **Share link**: the only browser-link sharing surface. The folder comes from
  Settings or onboarding; idle shows the folder with `Change in Settings` and
  `Start sharing`, active shows QR code and URL with Copy link / Open in
  browser, link/Quick Share status and warnings, and a live folder-contents
  list with Reveal and Refresh. Drives the same share session as the CLI via
  `src/session.rs` (`start_share_with_stats`). Browser uploads and Quick Share
  receives are saved to this folder with the approval policy above.
- **Activity**: in-memory session analytics backed by `src/stats.rs`
  (`StatsSnapshot`): the UI redraws on change (at most every 100 ms) and does not poll while idle; live aggregate speed is the
  sum of per-transfer trailing-2 s window speeds (0 when stalled), combined ETA
  from remaining active bytes, completed file/byte totals (counted only on
  successful finish; failed/cancelled rows show moved bytes in history but are
  excluded from completed totals), average speed and files per second over
  accumulated active transfer time (gaps ≤1 s between progress events; idle
  excluded), peak observed speed (highest aligned 1-second bucket, including
  active/failed traffic — observed throughput, not link capacity), files per
  second shown at ≥10 completed files, active transfer count, per-direction
  breakdown (browser upload/download, Quick Share send/receive), newest 60
  one-second speed buckets, and newest 50 history rows (newest first; browser
  rows named by filename, Quick Share rows by device; cancelled/failed
  distinguished; local HH:MM timestamp). Nothing persists across launches.
  Two-click reset clears counters/history/series/clock, preserves in-flight
  transfers, and rebases them so only post-reset bytes count.
- **Appearance and themes**: `GuiSettings.theme` (default `cream`) selects a
  built-in family — `cream` (warm: Cream light, Midnight dark) or `ocean` (cool:
  Ocean light, Ocean Dark dark) — or `custom` to load `theme.json` beside
  `gui-settings.json`; a JSON path in `theme` loads that file directly.
  `GuiSettings.theme_mode` (`light`, `dark`, or `auto` default) chooses which
  palette applies; `auto` follows the system appearance (`Cx::system_dark`).
  An older saved `theme: "midnight"` normalizes to `cream` + `dark`. Native
  chrome follows the mode via `AppHandle::set_color_scheme` (`Light`, `Dark`,
  or `System`). Custom files accept optional `name`, `base` (`cream` or
  `ocean`), and optional `light`/`dark` sections each containing a `colors`
  object overriding any palette key (`bg`, `card`, `card_border`, `ink`,
  `text`, `muted`, `accent`, `accent_hover`, `accent_dark`, `accent_soft`,
  `green`, `green_dark`, `green_soft`, `red`, `red_soft`, `amber`,
  `amber_soft`, `blue`, `blue_soft`, `code_bg`, `row_bg`, `hover`, `press`,
  `track`, `shadow`). Legacy single-palette files (`base` + bool `dark` +
  top-level `colors`) still load. Settings → Appearance shows Mode segments
  (`Light`/`Dark`/`Automatic`), Cream/Ocean/Custom theme tiles with live
  previews, an `Active: {name} · {Light|Dark}` line, and a Create/Reload
  `theme.json` button; the custom file path and format live in tooltips, and
  invalid/missing custom files fall back to Cream with a readable error. The
  starter template is mirrored in `gui/theme.example.json`.
- **Settings sheet**: click-through tab strip (`settings-tabs`) with
  `Appearance`, `Share link`, `Quick Share`, `Background`, and `Advanced`
  sections rendered one at a time. Auto-saving fields cover appearance/theme;
  received-files folder (native folder dialog; default `~/Downloads/Lanslice`),
  include hidden, and read-only under Share link; Quick Share toggle, device
  name, and trusted networks (current subnet shown; Add current network /
  Remove) under Quick Share; Keep running when closed, Start at login,
  Notifications, and (macOS) Keep Mac awake while plugged in under Background;
  port and per-file upload limit under Advanced, with validation shown on
  Start sharing. Persisted in
  `gui-settings.json` at the platform config path
  (`~/Library/Application Support/lanslice/gui-settings.json` on macOS,
  `$XDG_CONFIG_HOME/lanslice/gui-settings.json` on Linux,
  `%APPDATA%\lanslice\gui-settings.json` on Windows). Appearance updates immediately. Receive changes apply when Settings closes.
  Settings carry over between versions: a value that cannot be read falls back to
  its own default with a warning and a backup of the file, settings written by a
  newer version are kept, and changes are saved before quitting.
  Link changes apply the next time sharing starts. The folder shortcut opens Share link directly.
- **Onboarding**: first-run four-step guided overlay when persisted
  `GuiSettings.onboarded` is `false` (default `false`); step 2 can choose the
  shared folder. Skip/Esc/completion sets `onboarded = true`; replaying from `?`
  or ⌘? starts at step 1 and leaves the flag set.
- **Read-only** disables browser uploads and Quick Share (including sending and
  incoming receives, with the Quick Share preference retained). The UI states
  this explicitly.
- **Shortcuts and tooltips**: tooltips are built through a helper that appends
  the matching keycap so copy and dispatch cannot drift; ⌘, Settings, ⌘? guide
  (also `Cmd+Shift+/`), ⌘O add files, ⌘D find nearby devices, ⌘↩ primary
  action, ⌘C copy link, ⌘R refresh folder list, Esc closes Settings/onboarding
  or cancels reset, with tab-scoped resolution and suppression while overlays
  are open (Ctrl on non-macOS).
- Run on macOS with `bash gui/scripts/bundle-macos.sh` to build and open
  `dist/Lanslice.app` (Info.plist, `gui/icon.icns`, ad-hoc signature; requires
  `protoc` in `PATH` and one network fetch of the pinned Rune git dependency).
  `cargo run -p lanslice-gui` remains available for development. The macOS app
  menu registers `Settings…` (`id: settings`, key equivalent `⌘,`); choosing it
  while the guide is open dismisses the guide before opening the sheet.
- Performance: dependency crates are optimized even in the dev profile; the
  release `.app` is recommended for transfers. The web server sets
  `TCP_NODELAY`, streams downloads in 256 KiB chunks, and buffers uploads in
  1 MiB blocks before writing. macOS builds `rqs_lib` with
  `default-features = false` (no BLE/CoreBluetooth; mDNS + TCP + QR only) and
  only non-macOS targets enable `experimental`, so a Bluetooth prompt cannot
  gate startup advertisement.
- Headless snapshots: `--list-scenes` returns ten deterministic scenes in
  order — `idle`, `send`, `sharing`, `activity`, `onboarding`, `settings`,
  `trusted`, `incoming`, `midnight`, `ocean` — rendered with `--snap`/`--tree`
  and `--scene <id>`; `gui/scripts/verify.sh` captures all ten plus tall
  variants, hover states, a Settings `device-name` smoke script (Quick Share
  tab), the Settings menu dispatch, header Settings button dispatch, and Share link /
  Quick Share / Advanced section-tab snapshots. Snapshot checks and visual
  inspection pass on macOS.
- Packaging: `gui/scripts/bundle-macos.sh` + `gui/rune.toml` (also usable with
  `rune bundle`); notes in `gui/PACKAGING.md`. Identifier `dev.lanslice.gui`,
  `gui/icon.icns` generated from the padded SVG artifact `gui/icon.svg` by
  `gui/scripts/render-svg.swift`; Info.plist includes local-network and
  Bluetooth usage descriptions and disables App Nap (`LSAppNapIsDisabled`). The
  GUI header renders
  `web/assets/favicon.svg` directly so it matches the web mark and app icon.
- Future OS sharing entry points (Finder/Explorer context menu with two
  actions) are specified in `ROADMAP.md`.
- Honest limits: real-device Quick Share transfer is unverified on hardware;
  the GUI is verified on macOS only (Linux and Windows untested); headless
  snapshots do not cover a real window, native dialogs, drag-and-drop from
  Finder, or live networking.

Crate layout:

- `gui/Cargo.toml` — package `lanslice-gui`, binary `lanslice-gui`, Rune git
  dependency pinned by rev, depends on the root `lanslice` library.
- `gui/src/main.rs` — app state, Rune `AppSpec`, ten headless snapshot
  scenes, command/event wiring between UI and backend, dynamic native menu
  items, theme selection and native appearance sync.
- `gui/src/backend.rs` — background Tokio runtime owning the always-on
  `QuickReceiver`, share session, stats tracker, incoming accept/reject
  commands, and send-only Quick Share fallback.
- `gui/src/settings.rs` — persisted `GuiSettings` (including `onboarded`,
  `theme`, `theme_mode`, `run_in_background`, `notifications`, and `keep_awake`,
  with legacy `midnight` migration), platform config path, validation and
  conversion to `ShareSettings`.
- `gui/src/notify.rs` — native notifications (approval requests with Accept/
  Decline and PIN, auto-accepted, received, failed) and their lifecycle.
- `gui/src/platform.rs` — macOS platform integration: login item via
  `SMAppService`, login-launch Apple-event detection, Dock icon show/hide,
  notification/local-network permission helpers, and AC-only keep-awake.
- `gui/src/tray.rs` — menu bar (tray) icon, status line, and menu actions.
- `gui/src/theme.rs` — Cream/Ocean theme families with light/dark variants
  (Cream/Midnight, Ocean/Ocean Dark), `ThemeMode`, accent/hover/scrim
  derivation, custom `theme.json` light/dark section loading/validation with
  legacy single-palette compatibility, starter template writer, and tests.
- `gui/src/ui.rs` and UI modules under `gui/src/ui*.rs` — Rune views for the
  header/tabs, file-first Send files, Share link, Activity, Settings sheet, and
  onboarding overlay.
- Backend support in the root crate: `src/stats.rs` (session `Stats` and
  `StatsSnapshot`), `src/session.rs` (`start_share_with_stats`,
  `start_receiver_with_stats`), `src/net.rs` (CIDR/current-network trust
  helpers), and `src/quick.rs` (`ReceivePolicy`, `IncomingRequestView`,
  `QuickReceiver::start_with_policy`, incoming queue, send-only `QuickSender`).
  GUI modules include `gui/src/ui_incoming.rs`.
- `gui/README.md` — standalone GUI guide; `gui/REDESIGN.md` — authoritative UX
  and copy spec. `docs/STATE.md` and `docs/decisions/` — current state and
  decision records.


## Background mode, notifications and start at login (desktop, 0.2.0)

Confirmed by the user on 2026-12-22. macOS is the verified target; other
platforms use the same code where Rune supports it and are untested.

- **Close keeps running.** With `run_in_background` (default `true`) closing the
  window leaves the process, Quick Share receive and any active share link
  running. With it off, closing quits. ⌘Q and tray **Quit Lanslice** always quit.
- **Menu bar icon.** Present whenever the app runs. Menu: status line, Open
  Lanslice, Review Incoming Transfer…, Receive via Quick Share, Start at Login,
  Stop Sharing Link (only while sharing), Open Received Files Folder, Settings…,
  Quit Lanslice.
- **Dock icon** is hidden while the window is closed and returns when it opens.
  Reopening from Finder, Spotlight or `open` shows the window.
- **Notifications** (`notifications`, default `true`):
  - waiting for approval: sender, files, size and PIN, with **Accept** and
    **Decline** buttons; clicking the body opens the approval dialog. Only an
    explicit Accept press accepts. Dismissing does nothing.
  - auto-accepted on a trusted network: says who is sending what.
  - received (Quick Share or browser upload): who/what/size; click reveals the
    received-files folder. Failed Quick Share receives say so.
  - an approval notification is withdrawn once the request is resolved or gone.
- **Start at login** is off by default and uses the OS login item
  (`SMAppService` on macOS) as the only source of truth. It is not stored in
  `gui-settings.json`. A login launch starts without a window or Dock icon.
- **Keep awake while plugged in** (`keep_awake`, default `false`, macOS only):
  prevents idle system sleep on AC power while receiving is on. The display may
  sleep. A sleeping or lid-closed Mac is not visible to other devices.
- **Staying visible.** App Nap is disabled. The receiver restarts after wake and
  after a local-network change, and retries after a failed start. Restarts wait for
  live transfers and pending approvals. After a wake or network change, a
  transfer with no progress for 2 minutes, or an approval or search left
  unanswered for 10, counts as dead and no longer holds the restart back.
- Approval policy is unchanged: background mode never auto-accepts anything the
  trusted-network rule would not.

## Quick Share switch and Share menu (desktop)

Requested by the user on 2026-12-22.

- **Header switch** turns Quick Share on and off, the same setting as Settings and
  the menus. It is disabled, with a tooltip saying why, while Read-only is on,
  while a link is shared (a running share keeps the setting it started with), and
  while a Quick Share transfer or approval is in progress.
- **Share menu (macOS).** Lanslice appears when sharing files from Finder or any
  app that shares files. Choosing it opens the window on Send files with those
  files added and starts looking for devices. Nothing is sent until the user picks
  a device and presses Send.
- Files shared during an outgoing transfer are added when it finishes. A finished
  transfer still on screen is cleared first. Folders are refused with a message.
  Sharing never answers or hides an approval that is waiting.
- macOS leaves new Share menu entries off. The user turns it on with **Add
  Lanslice to Finder's Share menu** on the empty Send files screen or **Show in
  the Share menu** in Settings → Background. The app never turns it on by itself,
  and macOS holds the only record of the choice.
- The extension is sandboxed, has no network access, never reads file contents,
  and can only pass file locations to the app that contains it. Lanslice does not
  become a default app or appear under Open With.

## Control Center tile (desktop)

macOS 26 and later can offer a Control Center tile for Quick Share receiving.
**Offer a Control Center tile** in Settings → Background (macOS 26+ app bundle
only, on by default, saved) lists the tile; off removes it from Control Center.
The choice is applied again at each start. The user adds the tile in
Control Center (**Edit Controls**, search for Lanslice). The tile shows `on`,
`off` or `locked` (Read-only on) and sends `on`/`off` requests. A request uses
the same setting and conditions as the header Quick Share switch and never
accepts transfers or changes trusted networks. A request while the app is not
running starts it in the background without a window or Dock icon. Quitting
writes `off`.

## Transfer card (desktop)

Requested by the user on 2026-12-22. macOS hides two notification buttons behind
"Options" and has no progress bar, so Lanslice draws its own card in the top
right corner, below the menu bar, on the display under the pointer. It never
takes keyboard focus. It follows the `notifications` setting.

One card at a time, in this order: oldest unanswered approval, fresh result,
running receive. A line says how many more are waiting.

- **Approval:** sender, PIN, file names, count and size, with **Decline** and
  **Accept** always visible. Only a press on Accept accepts. Accept is ignored for
  the first 600 ms after the card appears or changes to another request, so a
  click meant for something else cannot accept. × hides the card and leaves the
  request waiting. Pressing the body opens the app.
- **Receiving:** progress bar, percent, bytes done and total, speed, time left. It
  stays until the transfer ends or × hides it. A hidden transfer does not come
  back; its result arrives as an ordinary notification.
- **Received:** who, what, size, with **Show in Finder**, which selects the saved
  files. It hides after 15 s, but not while the pointer is over it.
- Accepting a request clears results already seen, so its progress shows at once.
- **Failed:** says so; same timeout. A declined or cancelled transfer shows nothing.
- A sender that vanishes mid-transfer ends it at once, as failed. A request whose
  sender leaves before an answer just disappears.
- The first answer to a request stands, wherever it was given.
- Browser uploads (one transfer per file) are grouped into one card.
- Sender and file names are untrusted: control and bidi characters are removed
  and lengths capped, as in notifications.

System notifications are still posted, silently and without a banner, while the
card shows the same thing, so Notification Center keeps a history. They return to
normal banners when the card is hidden or unavailable. Pressing a "received" one
also selects the files. If the files are gone, the folder opens.

Saved paths live in memory only (`HistoryEntryView::paths`) and are never
serialized or sent to a web client.

## Installing and updating (macOS)

The DMG contains only **Lanslice.app**. Open the DMG and double-click
**Lanslice**; it offers to install or update the copy in Applications, then
quits itself and opens the installed app. Nothing uses the network. Other
platforms and copies not on a disk image start normally.

- **When it acts:** the running bundle is under `/Volumes/` on a read-only
  filesystem (checked with `statfs`), or its path contains `/AppTranslocation/`.
- **Target:** the bundle with the same name in `/Applications` if present, else
  in `$HOME/Applications` if present, else `/Applications`. An existing target
  must be a real directory (not a symlink) with the same
  `CFBundleIdentifier`.
- **Versions:** `LansliceVersion` from both Info.plists compared as SemVer
  including pre-releases (`0.2.0-alpha.10` > `0.2.0-alpha.9`, `0.2.0` >
  `0.2.0-rc.1`). Dialogs: none installed — Install/Cancel; older installed —
  Update/Cancel; same version — Open/Reinstall/Cancel (Open default); newer
  installed — Open Installed/Replace Anyway/Cancel (Open Installed default).
  Cancel or Esc exits without starting this copy.
- **Install:** `/usr/bin/ditto` copies to a unique hidden 0700 staging folder
  beside the target; `codesign --verify --deep --strict` and matching bundle
  id/version must pass. Running copies at the target (never this process) are
  asked to quit with `terminate()` and given up to 15 s; no force-kill. The old
  app moves to a backup in staging, the new one into place; a failed second
  rename restores the old app. Staging and backup are deleted only after
  success. Any failure removes staging, leaves the installed app intact, and
  reopens it if it was quit. The target is opened with `/usr/bin/open` (with
  `--env HOME=...` when `HOME` differs from the passwd home). A volume under
  `/Volumes/` is ejected after exit by a detached `/bin/sh` helper with a fixed
  script.
- **Errors:** an `NSAlert` titled "Lanslice could not be updated" with one plain
  sentence; a non-writable Applications folder says to drag Lanslice there
  instead. No shell strings are built from paths.

## Files and ownership

- `src/` — Rust backend/CLI (lead).
- `web/` — static frontend: `index.html`, `assets/app.css`, `assets/app.js`, `assets/favicon.svg`,
  `assets/fonts/*` (frontend worker). Embedded into the binary with `include_str!`/`include_bytes!`.
- `tests/` — Rust unit/integration tests.
- `SPEC.md`, `README.md`, workflows, packaging.

## Frontend requirements (web/)

- Vanilla HTML/CSS/JS, zero external requests, no inline styles/scripts, works offline.
- Phone-first responsive at 320px → tablet → desktop; all touch targets ≥44px; no horizontal
  page scroll. Desktop uses two columns (browse + upload), mobile puts upload first.
- Brand **lanslice**: default Cream theme family (warm cream background, ink text, signal-orange accent in light; Midnight dark variant, Ocean/Ocean Dark cool family, and custom JSON light/dark themes available), local Manrope +
  JetBrains Mono fonts (in `web/assets/fonts/`), subtle grid/beam motif, rounded cards, strong
  typographic hierarchy. Distinctive and polished, not a generic admin dashboard.
- Header (brand + "Local network only" pill); hero showing shared folder name, counts/size,
  Quick Share-ready badge when `info.quickShare`; read-only notice when applicable.
- Upload card: drop zone + "Add files" + "Add folder", uploads target the currently open folder
  (snapshot at queue time), full folder structure preserved, hidden/reserved files skipped,
  sequential uploads via XHR with progress/speed, cancel/remove, size-limit pre-check,
  rename notices, clear completed, aria-live announcements.
- Browse card: breadcrumbs, refresh, local name filter, loading skeleton, error+retry, empty
  state, no-match state, folder rows (tap to open, pushState ?path=), file rows (download via
  `api/download?path=...`, download icon, type-colored SVG icon, size + modified metadata).
  Browser back/forward works. Do not use `innerHTML` with server strings; build DOM safely.
- Footer: "Direct over your local network · No cloud, no account".
- Send card (only when `info.quickShare`): per-file send button stages files
  from the shared folder; "Find nearby devices" discovers LAN devices or shows
  the server-rendered QR (`api/quick/qr.svg`); device list with selection; send
  action with PIN callout, progress, cancel and result states; polls
  `api/quick/state` while discovering or transferring. The state payload's
  `incoming` approval queue is used by the desktop GUI; browser/CLI behavior is
  unchanged.
- `index.html` references `assets/app.css`, `assets/app.js`, `assets/favicon.svg` relatively.
- JS must parse with JavaScriptCore (`jsc`) and run in Safari/Chrome/Firefox current versions.

## Quick Share integration contract (lead)

Using pinned git dependency `rqs_lib` from `asulwer/rquickshare` rev
`8746139580ce46376f6dc635fc2737c4569653bf` (GPL-3.0):

- Receive: `RQS::new(Visible, qs_port, Some(share_dir))`, `set_device_name`, `run()`, subscribe
  `message_sender`; on `WaitingForUserConsent` prompt (or accept with `--yes`) and send
  `ChannelMessage { id, action: AcceptTransfer/RejectTransfer }`; print PIN/files; save text/URL
  payloads as timestamped `.txt` files in the shared folder at `Finished`; progress via
  `channel::subscribe_progress` + `ProgressGate`.
- Send: `run()`, `discovery_with_qr(tx)` → URL rendered as terminal QR; collect `EndpointInfo`
  events, choose target, send `SendInfo { id, name, addr: ip:port (or ble:<addr>), ob:
  OutboundPayload::Files(abs paths) }`; print PIN; follow progress/states to a final state.
- If Quick Share fails to start in receive mode, warn and keep the web/QR server running.
- Bound `rqs.stop()` with a timeout on exit to avoid wedging.

## Verification

- `cargo fmt --check`, `cargo clippy`, `cargo test` (unit + integration with a live local server:
  token gating, path traversal/symlink denial, list, upload incl. rename/limit/read-only, download
  incl. Range, headers, static assets).
- Real CLI smoke test: start `lanslice --yes` on this Mac; verify mDNS advert via `dns-sd -B`,
  HTTPS via the advertised LAN IP (not only localhost), QR renders, upload/download work,
  process exits cleanly with Ctrl+C.
- Browser E2E with preview tools at iPhone + desktop viewports: load, navigate, search, upload
  (file + folder), download, read-only, error states; screenshots inspected.
- Research summary + comparison table in README with dates and honest limits (no Android device
  available here; Quick Share interop needs a real-phone test).
