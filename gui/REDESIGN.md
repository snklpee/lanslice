# lanslice Rune GUI redesign — UX and copy spec

Implementation contract for the Rune GUI: screen structure, states, exact copy, shortcuts, themes, and snapshot scenes. Use the existing Manrope/JetBrains Mono pairing and the default warm Cream palette (ink + signal accent). Theme families Cream (Cream light / Midnight dark) and Ocean (Ocean light / Ocean Dark dark), plus custom `theme.json` palettes and Light/Dark/Automatic mode, swap the semantic palette tokens without changing layout.

## 1. Screen map and header

- **Window:** 1080×820 default, 900×640 minimum. Main content max-width 980, horizontal padding 28, 16 gap. No footer, hero card, feature bullets, version chip, or "Local network only" chip.
- **Integrated titlebar:** the header starts at y=0 and is the first child of the root, so the entire top band drags the window. It is 44 high with `Titlebar::new(44.0)`. macOS shows the system's own window buttons, centred in the band and grey when the window is not focused; the brand starts 14 after them (24 in full screen, where macOS hides them, and the header moves below the revealed menu bar). Other platforms use `.controls(false)` with self-drawn 14×14 circles (radius 7, 9 px gap; keys `window-close`, `window-minimize`, `window-maximize`), 16 leading padding, and dimming when a window action is unavailable. Trailing padding is 24, and the tabs stay centred in the window unless space is tight. Nothing interactive or branded may sit behind the controls.
- **Header (44 high):**
  - Left: window controls then the compact logo mark (24×24, the canonical `web/assets/favicon.svg` rendered as an image, keyed `brand-logo`) + `lanslice` wordmark (17 pt / 800), vertically centred with the tabs. It must match the web brand and the Dock/Cmd+Tab icon; no hand-drawn approximation.
  - Centre: tab list `Send files` (default), `Share link`, `Activity`, 44 high. Active tab uses orange underline and ink text.
  - Right: status chip, Quick Share switch (28 high pill, key `header-quick-share`; dimmed with an explanatory tooltip while Read-only, sharing a link, or transferring), Settings button (28 px high, key `settings-button`, focusable with accessible label `Settings` and tooltip `Settings (⌘,)`), and guide `?` icon (28×28, focusable with accessible label). The button is present in the header on every platform, including macOS; macOS also exposes **Settings…** (`⌘,`) in the application menu (after About).
  - The header's bottom hairline separates it from the tab body; drag hover / overlays never shift the header.
- **Status chip priority:** `Approve transfer` (amber, an inbound Quick Share request is waiting) → `Sharing` (green, link active) → `Sending` (orange, outbound Quick Share transfer active without a link). Hidden otherwise.
- **Main surface:** only the active tab plus inline notices. Never show Start/Choose-folder CTAs outside their one designated place.
- **Overlays:** Settings sheet, Onboarding overlay, and Incoming Quick Share approval cover the header and content with the theme's ink scrim (42% light themes, 62% dark themes); focus is trapped until closed. Approval is always topmost if it arrives while Settings or onboarding is open.
- **Native menus (macOS):** `Lanslice ▸ Settings…` (`⌘,`); top-level `Receiving` menu with `Review Incoming Transfer…` (`⇧⌘A`, enabled only when pending), checkable `Receive via Quick Share`, `Trusted Networks` submenu (`Add Current Network` when the live subnet is not yet trusted, `Manage Trusted Networks… (N)`, checked disabled entries for each trusted CIDR), separator, `Open Received Files Folder`, and `Choose Received Files Folder…`.
- **Window close and background mode:** with **Keep running when closed** (`run_in_background`, default on), closing the window hides it and removes the Dock icon while the app keeps running — the menu bar icon stays and Quick Share receive, an active share link, and pending approvals continue. Reopening from the menu bar (`Open Lanslice`), Finder, Spotlight, or `open` shows the window and restores the Dock icon. With it off, closing the window quits. `⌘Q` and **Quit Lanslice** always quit. A login launch starts without a window or Dock icon. Approval policy is unchanged in the background, and closing the window never accepts a transfer.
- **Menu bar (tray) icon:** present whenever the app runs, with accessibility label `Lanslice — {status}`. Menu order: disabled status line (`Receiving off (read-only)`, `Receiving off`, `1 transfer waiting` / `{n} transfers waiting`, `Visible as {device name}`, or `Starting…`), separator, `Open Lanslice`, `Review Incoming Transfer…` (`Review Incoming Transfers ({n})…` when more than one; disabled when none), separator, checkable `Receive via Quick Share` (disabled while Read-only is on), checkable `Start at Login` (disabled when unavailable), `Stop Sharing Link` (only while a link share is active), `Open Received Files Folder`, separator, `Settings…`, `Quit Lanslice`.

## 2. Send files tab

File-first: pick arbitrary files from anywhere, then discover a device or show a QR code. No shared folder or active link is required.

### Layout

- **Empty:** centred dropzone (max-width 720, min-height 320, dashed border): `Drop files to send`; body `Drop files anywhere on this tab, or choose them from Finder.`; primary button `Add files…`. No device card until at least one file exists. On pointer hover the card keeps its shape with a warm accent-tinted fill (`accent_soft` at 45%) so it never blends into the page background.
- **Dragging over the tab:** dim tab scrim with centred `Drop files to add` (opaque card with orange dashed border over a 86% page-colour scrim). Drop anywhere on the tab.
- **Staged (two columns, 1.05fr / 0.95fr):**
  - Left card `Files`: summary `{n} files · {size}` (singular `1 file`), secondary `Add files…`, scrollable rows (type badge, filename, size, remove `×`), max 200 rows.
  - Right card `Nearby devices` with the states below.
  - Bottom action bar: left summary `{n} files · {size}`; right primary `Send {n} files ({size})` (`Send 1 file ({size})`), disabled until a device is selected.
- **Picker/drop rules:** `Add files…` opens a multi-select file picker; repeated picks append files from any folders. Deduplicate by canonical path. Folder items are rejected:
  - Only folders dropped: `Folders can't be sent. Choose individual files.`
  - Mixed drop: add valid files and show `Folders can't be sent. Added {n} file instead.` / `Added {n} files instead.`
  - Over 200 files: `You can send up to 200 files at once.`
  - Duplicate basenames: `Two files are both named "{name}". Rename one or send them separately.`
  - Notices sit under the Files header, dismiss after 4 s, and use `role="status"` (errors `role="alert"`).

### Nearby devices states

- **Idle:** heading `Nearby devices`; body `Find Android devices on your local network, or show a QR code.`; buttons `Find nearby devices` (secondary) and `Show QR code` (ghost).
- **Discovering:** spinner row `Looking for nearby devices…` + `Stop` (ghost); `Show QR code` remains available. Device rows appear live below as they are found.
- **Devices found, discovery stopped:** radio list (`role="radio"`, single-select) with device name + kind chip `LAN`, `QR`, or `Bluetooth`; selected row has orange border and filled radio. Buttons `Find nearby devices` and `Show QR code`.
- **No results after stopping:** `No devices found.`; body `Make sure Quick Share is on for the phone, then try again.`; buttons `Find nearby devices` and `Show QR code`.
- **QR shown:** QR panel above/below the list: 122 QR image, heading `Scan to connect your phone`, body `Use the Android camera or Quick Share scanner.`, button `New QR code`. The initial trigger button is `Show QR code`; the QR panel button label is always `New QR code`.
- **Quick Share off:** replace controls with notice and `Open Settings` button.
  - Read-only: `Quick Share is off while Read-only is on.`
  - Disabled: `Quick Share is off. Turn it on in Settings to send to Android devices.`
- **Engine lifecycle:** sending and discovery reuse the always-on visible Quick Share receiver when it is running. If that receiver is unavailable, `Find nearby devices`, `Show QR code`, or `Send` starts the send-only fallback engine; it never accepts incoming files and stops when staging is cleared (`Send more`, `Done`, removing the last file). Starting a link share replaces either engine and cancels any active send transfer with `Transfer cancelled because link sharing started.`

### Sending and result states

- While a transfer is active, the right card is replaced by the transfer panel; staged rows are locked (`Add files…` disabled, remove buttons disabled) and the bottom action bar is hidden.
- **Transfer panel:** device name, status chip, state line, optional PIN block, progress bar and stats, file rows, `Cancel` button. Chips: `Connecting`, `Waiting for PIN`, `Sending`, `Cancelling`, `Sent`, `Not sent` (rejected/disconnected/failed), `Cancelled`. State lines:
  - `connecting`: `Connecting…`
  - `waiting`: `Waiting for confirmation…`; PIN block shows label `PIN`, six digits, caption `Confirm this matches the PIN on your phone.`
  - `sending`: `Sending…`; progress line `{sent} of {total} · {pct}%`; live line `{speed} · ETA {eta}`; button `Cancel`.
  - `cancelling`: `Cancelling…`; button disabled.
  - `finished`: chip `Sent`; notice `Sent {n} files to {device}.` (`1 file`); button `Send more` clears files, clears transfer, returns to empty state.
  - `rejected`: `The phone declined the transfer.`
  - `cancelled`: `Transfer cancelled.`
  - `disconnected`: `The connection closed before the transfer finished.`
  - `failed`: backend error text if present, otherwise `The transfer failed.`
  - Failure/cancel results show buttons `Try again` (restore staging with the same files and selected device if still listed) and `Done` (clear and return to empty state).

## 3. Share link tab

The only place for browser/QR folder sharing. The folder comes from Settings or onboarding; there is no folder picker here and no Start button elsewhere.

- **Idle:** one folder card: label `Folder`, folder name, display path (`~` shortened), ghost `Change in Settings`; body: when Quick Share is enabled, `Quick Share receive stays on while Lanslice is open, saving incoming files here. Start to show a browser QR code and link.`; primary `Start sharing` (busy `Starting…`). If no folder is configured, show `No folder selected` / `Choose a folder in Settings.` and primary `Open Settings` instead of Start. If Quick Share is off, body `Start to show a QR code and link for this folder. Quick Share receive is off in Settings.`
- **Starting:** folder card with disabled `Starting…`; status line `Opening your link…`. Failure shows the backend message in an inline alert and returns to idle.
- **Active:** header status `Sharing`; folder card shows active folder, name/path and primary `Stop sharing` (busy `Stopping…`). Controls for settings changes remain in Settings and apply next start.
- **Active body:**
  - **QR card (left):** 188 QR image, heading `Scan to open`, body `Scan with any phone camera to browse, download and upload.`; URL in a monospace field; buttons `Copy link` (primary) and `Open in browser` (secondary). Copy success shows inline `Link copied` for 2 s (announced in a live region).
  - **Link status card (right):** rows `via {iface} · {ip} · port {port}` (omit `via …` when loopback); chip `Browser + Quick Share` or `Browser only`; `Read-only` amber chip when applicable. Certificate block: label `Certificate SHA-256`, the 64-hex fingerprint in monospace grouped in 4-character chunks (8 groups per line, two lines, wrapping without clipping), and hint `Each share has a new self-signed certificate. Compare this fingerprint with the one in your browser before continuing.` Quick Share copy:
    - Ready: `Quick Share receive is on while this link is running. Incoming files are saved to this folder; untrusted senders wait for your approval.`
    - Read-only: `Quick Share is off while Read-only is on. Browser uploads are off too.`
    - Disabled: `Quick Share is off. Browser and QR sharing only.`
    - Loopback warning: `No LAN address found. This link only works on this computer.` Render `quick_warning` verbatim when present.
  - **Files card (full width):** heading `Folder contents`; right side count chip `{n} items`, ghost `Reveal`, ghost `Refresh folder list`. Rows use type badge, name, metadata (`Folder · {date}` or `{size} · {date}`). Auto-refresh continues while sharing; `Refresh folder list` forces an immediate rescan.
    - Empty: `This folder is empty.` / `Files uploaded from a phone or received with Quick Share will appear here.`
    - Error: `Cannot read this folder: {e}` in an alert.

## 3.5 Incoming Quick Share approval

Topmost modal dialog (520 wide) over a 42% ink scrim, with a 22 radius card, `Incoming Quick Share` orange eyebrow, title `{sender} wants to send {n} file(s)`, summary `{n} files · {size}`, up to 5 filenames (plus `and {n} more`), and destination line `Files are saved to {folder name}.`. If the request carries a PIN, show the `incoming-pin` amber block with `PIN`, large digits, and `Confirm this matches the PIN shown on {sender}'s phone.`; otherwise `Confirm with {sender} before accepting these files.` If more requests are queued, show `{n} more request(s) waiting.` Buttons: secondary `Decline` (`incoming-reject`) and primary `Accept files` (`incoming-accept`, autofocused). Actions remove the request optimistically and send Accept/Reject to the backend. `Esc` and page shortcuts do nothing while the dialog is open; there is no automatic acceptance unless the current network is in Trusted networks. Tooltips: `Decline this transfer` and `Save these files to your received-files folder`.

## 3.6 Transfer card (desktop)

A small non-focusable overlay card in the top-right corner, below the menu bar, on the display under the pointer. It follows the `notifications` setting. One card at a time: oldest unanswered approval, fresh result, then running receive; a line says how many more are waiting. System notifications still post silently to Notification Center while the card shows the same thing, returning to banners when the card is hidden or unavailable.

- **Approval:** sender, PIN, file names, count, and size, with `Decline` and `Accept` always visible. Only a press on `Accept` accepts, and Accept is ignored for the first 600 ms after the card appears or changes to another request. `×` hides the card and leaves the request waiting; pressing the body opens the app.
- **Receiving:** progress bar, percent, bytes done and total, speed, and time left; stays until the transfer ends or `×` hides it (a hidden transfer does not return; its result arrives as an ordinary notification).
- **Received:** who, what, and size with `Show in Finder`, which selects the saved files. Hides after 15 s unless the pointer is over it. **Failed** uses the same timeout; declined or cancelled transfers show nothing.
- Browser uploads (one transfer per file) are grouped into one card. Sender and file names are sanitized (control/bidi characters removed, lengths capped) as in notifications.

The card cannot appear on the lock screen and does not honour Focus or Do Not Disturb. Release versions follow SemVer (`0.2.0-alpha.9`); the UI still shows no version chip.

## 4. Settings sheet

Centred modal sheet (600 wide, max-height window − 64, scrolling body, fixed header/footer). Header `Settings` + close `×`. Settings save automatically. Show receive and link timing only in relevant sections. The folder shortcut opens Share link directly.

**Navigation:** a click-through tab strip (`settings-tabs`, role `tablist`, label `Settings sections`) under the persistent note with role `tab` controls `Appearance` (`settings-tab-appearance`), `Share link` (`settings-tab-share`), `Quick Share` (`settings-tab-quick`), `Background` (`settings-tab-background`), and `Advanced` (`settings-tab-advanced`). The active tab uses the accent-soft fill and accent-dark text; only the selected section body renders, making the sheet compact (no single long scroll). Selecting a tab keeps the sheet open and updates `State.settings_section`; sections reset to Appearance in snapshot scenes. A11y: tabs report selected state, are focusable, and activate on Return/click.

### `Appearance` tab

- `Mode` (`theme-mode-picker`, role `radiogroup`, label `Theme mode`): three equal radio segments in a row — `Light` (`theme-mode-light`, tooltip `Always use the light appearance`), `Dark` (`theme-mode-dark`, tooltip `Always use the dark appearance`), and `Automatic` (`theme-mode-auto`, tooltip `Follow the system appearance`). Selected segment uses `accent_soft` fill, 2 px `accent` border, and 750-weight text. Selecting sets `GuiSettings.theme_mode` (`light` / `dark` / `auto`) and persists immediately; Automatic follows the system appearance live, while explicit Light/Dark force it. Native menus/dialogs use matching `ColorScheme` (`Light`, `Dark`, or `System`).
- `Theme` (`theme-picker`, role `radiogroup`, label `Theme`): three equal radio tiles — `Cream` / `Warm` (`theme-cream`), `Ocean` / `Cool` (`theme-ocean`), `Custom` / `theme.json` (`theme-custom`). Each tile shows a four-swatch preview (bg, card, accent, text) of the family's current effective variant (light previews in Light, dark previews in Dark): Cream previews Cream or Midnight; Ocean previews Ocean or Ocean Dark. Selecting sets `GuiSettings.theme` (`cream` / `ocean` / `custom`) and persists immediately. Tiles are focusable/Return-activatable, report selected state, and have 2 px accent selected border.
- Active line + action row: left `Active: {variant name} · {Light|Dark}` (e.g. `Active: Cream · Light`, `Active: Midnight · Dark`, `Active: Ocean · Light`, `Active: Ocean Dark · Dark`, or `Active: {custom name} · {Light|Dark}`); right secondary button `Create theme.json` when the custom file is missing or `Reload theme.json` when present (`theme-custom-file`, 30 high). Creating writes the starter file and selects Custom; reloading re-reads the file into the running window.
- **Theme creation info is only in tooltips** (not visible copy): the Custom tile and the Create/Reload button both carry a tooltip with the custom file path and schema, beginning `Custom theme file: {display path}. Click Create to write a starter JSON, or edit the file and click Reload. JSON keys: name, base (cream or ocean), and optional light/dark sections, each with colors overriding any palette key (bg, card, card_border, ink, text, muted, accent, accent_hover, accent_dark, accent_soft, green, green_dark, green_soft, red, red_soft, amber, amber_soft, blue, blue_soft, code_bg, row_bg, hover, press, track, shadow).` No visible helper paragraph or custom-file path line is shown in the sheet.
- Invalid/missing custom files show an alert callout (`theme-error`) with the readable error and fall back to Cream; the stored selection is kept so editing and reloading recovers. Accepted theme selections are `cream`, `ocean`, `custom`, or a path to a JSON file. Legacy saved `theme: "midnight"` normalizes to `cream` + dark mode.

### `Share link` tab

- `Received files folder`: folder badge, name/path; secondary `Choose folder…` (native folder picker, title `Choose a folder to share`); helper `Quick Share receives and browser uploads are saved here. The default folder is created at startup; change it anytime.` Default is `~/Downloads/Lanslice`.
- Toggle `Include hidden files` — `Share dotfiles and hidden folders.`
- Toggle `Read-only` — `Turn off browser uploads and Quick Share.`

### `Quick Share` tab

- Toggle `Quick Share` — `Receive from and send to nearby Android devices.` When Read-only is on, show it disabled/off with subtitle `Off while Read-only is on.` (retain the saved preference). Quick Share receive stays on while Lanslice is open.
- `Device name` placeholder `lanslice (your-hostname)`. Tooltip: `Name shown to nearby Android devices`.
- **Trusted networks** block (`trusted-networks`): heading `Trusted networks`, helper `Auto-accept incoming files only while connected to a trusted network.`, secondary `Add current network` (disabled when no live subnet or it is already trusted; tooltip `Auto-accept incoming Quick Share files while connected to this network`), current network line `Current network: {cidr}` / `Current network: {cidr} (trusted)` / `No Wi-Fi/Ethernet network detected.` List rows (mono CIDR, green dot, ghost `Remove`, tooltip `Stop auto-accepting transfers on this network`); empty copy `No trusted networks. Every incoming transfer asks for approval.`
- Closing copy: `Quick Share receive stays on while Lanslice is open. Incoming files are saved to the received-files folder above; untrusted senders wait for your approval.`

### `Background` tab

- Toggle `Keep running when closed` (`toggle-run-in-background`, default on) — `Closing the window leaves Lanslice in the menu bar, still receiving files.`
- Toggle `Start at login` (`toggle-start-at-login`, off by default; the OS login item is the only source of truth) — `Open Lanslice in the menu bar at login, without a window.` When the login item requires approval, show `Allow Lanslice in System Settings → Login Items` with secondary `Open Login Items` (`open-login-settings`, tooltip `Open Login Items in System Settings`). When the app is not in Applications, show `Move Lanslice to the Applications folder to start at login.` Errors appear inline.
- Toggle `Show in the Share menu` (`toggle-share-menu`, macOS app bundle only, off by default; the OS is the only source of truth) — `Right-click a file in Finder, then Share, to send it with Lanslice.`
- Toggle `Offer a Control Center tile` (`toggle-control-tile`, macOS 26+ app bundle only, on by default; the OS is the only source of truth) — `Add it yourself in Control Center: Edit Controls, then search for Lanslice.`
- Toggle `Notifications` (`toggle-notifications`, default on) — `When someone sends you a file.` When macOS notification permission is denied, show `Notifications are turned off for Lanslice in System Settings.` with secondary `Open Notifications` (`open-notification-settings`, tooltip `Open Notifications in System Settings`). When unavailable, show `Notifications need the installed Lanslice app.`
- Toggle `Keep Mac awake while plugged in` (`toggle-keep-awake`, default off, macOS only) — `Stops idle sleep so nearby devices can find this Mac. The display can still turn off.`
- Footer helper (`background-footer`): `A sleeping Mac, or one with its lid closed, is not visible to other devices.`

### `Advanced` tab

- Intro copy: `Browser and QR share link server settings. Leave fields blank for defaults.`
- `Port` placeholder `Auto`, tooltip `Leave blank for a random free port`; `Upload limit per file` placeholder `Unlimited`, tooltip `Per-file limit, e.g. 500MB or 4GiB. Leave blank for unlimited.`; helper `Blank port picks a free port; blank limit means unlimited.` These server limits live under Advanced (not under Share link).

**Footer:** primary `Done`. Validation errors (`Port must be a number from 0 to 65535`, `Upload limit: {e}`, `Choose a folder to share first`) appear on Start sharing, not as sheet-field errors. Field edits save immediately.

## 5. Onboarding overlay

Centred card 560 wide with scrim. First launch shows it when `GuiSettings.onboarded` is `false`; `onboarded: bool` defaults to `false` and is persisted in the settings JSON. Replay from `?` always starts at Step 1 and does not clear the flag.

- **Progress:** left text `Step {n} of 4`; four dots (done ink, current orange, upcoming outline). Expose `Step {n} of 4` as the progress label.
- **Step 1 — `Send files`:** `Drop files anywhere on the Send files tab, or choose them from Finder. Then pick a nearby Android device and send.`
- **Step 2 — `Share a link`:** `Choose the folder for received files and shared links. Anyone on your network can scan the QR code to upload or download.` Include label `Folder to share`, current folder name/path, and button `Choose folder…`; choosing saves the folder immediately.
- **Step 3 — `Receive from Android`:** `Quick Share receive stays on while Lanslice is open. Incoming transfers ask for approval unless you trust the current network.`
- **Step 4 — `Track every transfer`:** `Open Activity for live speed, ETA, and transfer history. Press ? anytime to replay this guide.`
- **Buttons:** footer left `Skip` (steps 1–3 only); right `Back` (steps 2–4) and `Next` (steps 1–3). Step 4 primary is `Get started` on first run and `Done` when replaying.
- **Dismissal:** `Skip`, `Esc`, or completing sets `onboarded = true` and closes. `Esc` behaves exactly like `Skip`; `Back` does not dismiss. Overlay blocks page shortcuts and header clicks.

## 6. Activity tab

Analytics for the in-memory session since app launch or last reset. Stats come from real transfer events; the UI updates on change and does not poll while idle, the chart aggregates into aligned 1-second buckets (newest 60), and history keeps the newest 50 rows. Nothing is persisted across launches.

- **Empty state (no completed/active transfer and no samples):** centred card `No activity yet`; body `Send files or start a share link to see live stats here.`; `Reset stats` disabled.
- **Toolbar:** muted `This session`; right danger button `Reset stats`. First click changes it in place to `Confirm reset`; second click clears stats, history, chart, peak, and timing. Four seconds, `Esc`, or leaving the tab cancels the confirm. Reset does not cancel active transfers; measurement restarts from zero.
- **Live card:** label `Active transfer speed`; value `{speed}/s` or `0 B/s`; right `ETA {eta}` (`—` when speed is 0 or nothing is active); subtext `{n} active transfer · {direction} · {peer}` or `No active transfers`. Speed = per-transfer speed over the trailing 2 s window from progress events (zero when a transfer stalls), summed across active directions; ETA = remaining active bytes ÷ current aggregate speed; format `<60s` as `{n}s`, otherwise `{m}m {s}s`.
- **Metric cards (shown once the session has any activity; `Files per second` only at ≥ 10 completed files):**

| Label | Value example | Show when | Tooltip / formula |
| --- | --- | --- | --- |
| `Files` | `12` / `completed` | always | `Completed files since launch or last reset.` |
| `Transferred` | `248.6 MB` / `completed` | always | `Total size of completed files since launch or last reset.` |
| `Average speed` | `13.8 MB/s` / `while transferring` | always | `Completed bytes divided by active transfer time (when bytes were moving).` |
| `Peak observed speed` | `22.4 MB/s` / `1 s peak` | always | `Highest 1-second throughput observed this session, including active and failed transfers. This is observed throughput, not your link capacity.` |
| `Files per second` | `0.67 files/s` / `{n} files` | completed files ≥ 10 | `Completed files divided by active transfer time (when bytes were moving). Shown after 10 completed files.` |
| `Active transfers` | `1` / `Quick Share send · Pixel 9` | always | `Transfers moving right now, across all directions.` |

  Active transfer time accumulates wall-clock gaps (≤1 s) between progress events, excluding idle time. Completed counts and bytes update only when a transfer finishes successfully; failed and cancelled files are excluded from them, while the speed chart/peak reflect all observed throughput.
- **By direction card:** heading `By direction`; four rows with label, count/bytes, and a thin share-of-bytes bar: `Browser upload`, `Browser download`, `Quick Share send`, `Quick Share receive`. Tooltips: `Files uploaded from a browser into the shared folder.`, `Files downloaded from the shared folder in a browser.`, `Files sent from this Mac to an Android device.`, `Files received from an Android device while link sharing is active.`
- **Speed chart card:** heading `Speed`; 60 vertical bars, oldest left/newest right, orange; caption `Last 60 seconds · combined speed · peak {rate}/s` (or `Last 60 seconds · waiting for activity`). Tooltip: `Combined bytes per second across all directions. Each bar is one second.` Show the peak value at the top-left of the plot; no other axis labels.
- **History card:** heading `History`; rows newest first. Main line `{Direction} · {peer}`, subline `{n} files · {size} · {duration}`, trailing chip and time `{HH:MM}`. Status chips: `Uploaded`, `Downloaded`, `Sent`, `Received`, `Failed`, `Cancelled`. Browser rows are one per file and show the filename; Quick Share rows are one per transfer and show the device name. Empty history copy: `No transfers yet.` / `Completed and failed transfers will show up here.`

## 7. Tooltips and shortcuts

All control tooltips use Rune `.help("<text>")`; build them through one helper — `help(tip, Some(key))` yields `{tip} ({key})` — so tooltip copy and dispatched shortcuts cannot drift. Keycaps are Unicode glyphs as shown and are never added to visible button labels (except the inline `?` and `⌘?` in onboarding copy). Tooltips show on hover and keyboard focus.

| Control | Tooltip copy | Shortcut | Where shown |
| --- | --- | --- | --- |
| Settings button (all platforms) | `Settings (⌘,)` | `⌘,` | Header, all tabs |
| Theme mode segments | `Always use the light appearance` / `Always use the dark appearance` / `Follow the system appearance` | — | Settings, Appearance |
| `Accept files` / `Decline` (incoming approval) | `Save these files to your received-files folder` / `Decline this transfer` | — | Incoming approval dialog |
| `Add current network` | `Auto-accept incoming Quick Share files while connected to this network` | — | Settings, Trusted networks |
| `Remove` trusted network | `Stop auto-accepting transfers on this network` | — | Settings, Trusted networks |
| `Settings…` (macOS) | Native app-menu item with key equivalent `⌘,` (no tooltip) | `⌘,` | macOS menu bar, all tabs; opens the same sheet as the header Settings button, dismissing the guide first if it is open |
| Guide `?` | `Quick guide (⌘?)` | `⌘?` (`Cmd+Shift+/`) | Header, all tabs |
| `Port` field | `Leave blank for a random free port` | — | Settings, Advanced |
| `Upload limit per file` field | `Per-file limit, e.g. 500MB or 4GiB. Leave blank for unlimited.` | — | Settings, Advanced |
| `Device name` field | `Name shown to nearby Android devices` | — | Settings |
| `Add files…` | `Add files (⌘O)` | `⌘O` | Send files: dropzone and Files card |
| `Find nearby devices` | `Find nearby devices (⌘D)` | `⌘D` | Send files: devices card |
| `Show QR code` / `New QR code` | `Show QR code` / `New QR code` | — | Send files: devices card / QR panel |
| `Send {n} files ({size})` | Enabled: `Send to {device} (⌘↩)`; disabled: `Choose a device to send` | `⌘↩` | Send files: bottom action bar |
| `Start sharing` | `Start sharing (⌘↩)` | `⌘↩` | Share link: idle folder card |
| `Stop sharing` | `Stop sharing (⌘↩)` | `⌘↩` | Share link: active folder card |
| `Copy link` | `Copy link (⌘C)` | `⌘C` | Share link: active QR card |
| `Open in browser` | `Open in browser` | — | Share link: active QR card |
| `Change in Settings` | `Open Settings to change the shared folder` | — | Share link: active/idle folder card |
| `Refresh folder list` | `Refresh folder list (⌘R)` | `⌘R` | Share link: active Files card |
| `Reveal` | `Reveal in Finder` (macOS) / `Reveal folder` | — | Share link: active Files card |
| `Reset stats` | `Clear session stats and history`; confirm: `Click again to clear stats and history` | — | Activity toolbar |
| Close settings `×` | `Close settings (Esc)` | `Esc` | Settings sheet header |
| Window controls | `Close window`, `Minimize window`, `Enter full screen` or `Exit full screen` / `Restore window` / `Maximize window` | — | Header leading edge; dimmed/disabled when unavailable |
| `Skip` | `Skip guide (Esc)` | `Esc` | Onboarding steps 1–3 |
| `Choose folder…` | `Choose a folder to share` | — | Settings, onboarding step 2 |
| `Open Settings` (Quick Share off notice) | `Open Settings (⌘,)` | `⌘,` | Send files: devices card |
| `Stop` (discovery) | `Stop looking for devices` | — | Send files: discovering row |
| `Cancel` / `Cancelling…` | `Cancel transfer` | — | Send files: transfer panel |
| Remove `×` | `Remove {name}` | — | Send files: file rows |

**Shortcut resolution rules**

- `⌘,` opens Settings from the header Settings button on every platform or from the macOS app menu item; `⌘?` opens the guide (also accepts `Cmd+Shift+/`); `Esc` closes Settings or Onboarding (`Esc` in Onboarding equals `Skip`) and cancels `Confirm reset`; otherwise `Esc` is a no-op.
- While Settings or Onboarding is open, only `Esc`, dialog buttons, and standard Enter/click activation work; page shortcuts are suppressed.
- `⌘↩` activates the visible primary action: **Send** on Send files only when a valid selection exists (≥1 staged file, a selected device, no active/pending transfer); otherwise **Start sharing / Stop sharing** on Share link. It is a no-op when that primary is disabled (including Send files without a valid selection) or on Activity; it never triggers a hidden action from another tab.
- `⌘O` works only on Send files when not transferring and below 200 files. `⌘D` works only on Send files when ≥1 file exists, Quick Share is available, and no transfer is active; it starts the send-only engine if needed.
- `⌘C` copies the link only on Share link while active and when no text field has focus; otherwise native text copy/selection applies. `⌘R` forces a folder-list refresh only on Share link while active. Other tabs treat these as no-ops.
- On non-macOS builds, use `Ctrl` in tooltip text and key matching with the same scoping rules.

## 8. Accessibility

- Tabs use `tablist`/`tab` with selected state and arrow-key switching. Icon buttons expose `Settings` / `Quick guide` labels plus tooltip descriptions.
- Settings and Onboarding use modal dialog semantics (`role="dialog"`, label), move focus to the first control, trap Tab/Shift+Tab, mark background inert, and restore focus to the trigger on close. Onboarding's progress carries the text `Step {n} of 4`.
- Dropzone is a focusable control: Enter/Space opens the file picker; drag-and-drop is never the only way to add files. File rows expose `Remove {name}` labels.
- Device rows are a `radiogroup` with arrow-key movement and Space/Enter selection. Toggles use `role="switch"` with `checked` and the subtitle as description; text fields keep visible labels, not placeholders alone.
- Notices use `role="status"` (errors `role="alert"`). Copy confirmation, drop rejections, transfer status, and PIN appearance are announced; continuously updating speed/ETA is not a live region (avoid screen-reader chatter).
- Transfer progress uses `role="progressbar"` with min/max/now and text `{pct}%`; the chart exposes `role="img"` with label `Combined transfer speed over the last 60 seconds, peak {rate}/s` and never relies on color alone. Direction rows pair a color dot with a text label.
- Icon targets are at least 36×36; focus rings are 2 px ink/orange; orange text on cream uses the dark orange variant. Disabled controls are not focusable.

## 9. Copy style rules

- No paragraphs, no feature tours, and no bulleted tips on main screens. Guidance lives only in the four onboarding steps.
- Every body sentence is short and friendly; max two sentences per body, empty state, notice, or tooltip. One sentence is preferred.
- Sentence case for headings, buttons, toggles, and chips; `Quick Share` is always capitalised. Tabs are exactly `Send files`, `Share link`, `Activity`.
- Buttons are verb-first and have no trailing period. Busy labels end with `…`; disabled buttons keep their normal label unless the table above says otherwise.
- Use straight apostrophes (`'`), ellipsis (`…`), and spaced middle dots (` · `) for metadata. Use `files`, `folder`, `Android phone/device`, and `local network`; avoid protocol and engine jargon.
- Errors state what happened and what to do next without blame or exclamation marks. Pluralise explicitly (`1 file` / `{n} files`, `1 item` / `{n} items`).
- Use existing `human_size` formatting for bytes and rates (`{size}`, `{size}/s`). Rates in stats examples: `18.2 MB/s`, `0 B/s`; ETA: `1s`, `1m 20s`, or `—`.

## 10. Headless snapshot scenes

`--list-scenes` returns exactly these ids in this order; all render deterministically at 1080×820 with no real dialogs, network, or timers. Update `verify.sh` to capture all ten, plus scripts that click the header Settings button and each Settings section tab.

- **`idle`:** `Send files` tab empty dropzone; `onboarded = true`; defaults `folder = ~/Downloads/Lanslice`, empty device name/port/limit, Read-only off, hidden files off, Quick Share on, no trusted networks; no share, no send engine, no overlay; no status chip.
- **`send`:** `Send files` tab with staged `invoice-2026-12.pdf` (254,812 B) and `archive.zip` (18,642,944 B); devices `Pixel 9` (`LAN`, selected) and `Pixel 7a` (`QR`); discovery stopped, send-only engine active, no transfer; `Send 2 files (18.9 MB)` enabled; header `Quick Share on`.
- **`sharing`:** `Share link` tab active with demo folder `~/Downloads/Lanslice` (`Lanslice`), URL `https://192.168.1.24:45120/s/7Hk2mQ9vR4xLpN8sT1wYzA/`, IP `192.168.1.24`, iface `en0`, port `45120`, certificate fingerprint `9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08`, `quick_ready = true`, Read-only off, browser QR settled, copy status empty, and the six demo folder items (4 files, 2 folders); header `Sharing`.
- **`activity`:** `Activity` tab with populated analytics: 12 completed files, 248.6 MB, active Quick Share send to `Pixel 9` at `18.2 MB/s` with ETA `1s`, active transfer time 18.0 s, average `13.8 MB/s`, peak observed `22.4 MB/s`, files/sec `0.67 files/s` (12 ≥ 10), 1 active transfer; directions Browser upload 5 / 82.4 MB, Browser download 2 / 34.1 MB, Quick Share send 3 / 96.0 MB, Quick Share receive 2 / 36.1 MB; 60 deterministic chart bars peaking at 22.4 MB/s; 9 history rows matching the direction totals (5 Browser upload with filenames, 2 Browser download with filenames, 1 Quick Share send · Pixel 9, 1 Quick Share receive · Pixel 7a), newest first; active link share behind it, header `Sharing`.
- **`onboarding`:** onboarding overlay at Step 1 (`Send files`) over the empty `Send files` tab; `onboarded = false`; no share; header and tabs dimmed/inert behind scrim.
- **`settings`:** Settings sheet open over the `sharing` scene on the **Appearance** tab; `onboarded = true`; default settings fields as in `idle` (`theme = cream`, `theme_mode = light`); header/status dimmed behind scrim.
- **`trusted`:** the `settings` scene on the **Quick Share** tab with `trusted_networks = ["192.168.0.0/24"]` so Settings shows a trusted network row and remove button.
- **`incoming`:** `idle` scene plus an inbound request from `Pixel 9` with three files (`IMG_2041.HEIC`, `trip-notes.md`, `boarding-pass.pdf`), total `18.6 MB`, PIN `4821`; approval dialog topmost, header chip `Approve transfer`.
- **`midnight`:** `activity` scene with Cream family + dark mode (`theme = cream`, `theme_mode = dark`); Midnight warm dark palette, window controls still circular.
- **`ocean`:** `sharing` scene with Ocean family + light mode (`theme = ocean`, `theme_mode = light`); cool light palette with teal signal accent.
