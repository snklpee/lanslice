# Roadmap

Future work that is deliberately not part of the current build. The current
scope stays host-only, LAN/offline, and GPL-3.0.

## Finder / File Explorer sharing entry points

Goal: make Lanslice a real OS share target from a file manager's context menu,
on Finder (macOS), File Explorer (Windows 11), and the common Linux file
managers.

### Menu placement and wording

Use one parent entry with two clear actions, worded around what the user gets:

- Parent label: **Share with Lanslice** (or **Lanslice** inside the system
  Share sheet).
- Sub-action 1 (folder): **Share folder on local network** — starts (or
  switches to) a Lanslice link share for that folder, then focuses the app on
  the **Share link** tab with the QR/URL. This is the browser + Quick Share
  receive experience.
- Sub-action 2 (files): **Send to nearby device** — stages the selected files
  in **Send files**, switches to that tab, and starts device discovery (or
  opens the QR flow if no device appears). This uses Quick Share sending.

Avoid "Share folder on the network" + "Share with Quick Share" because "share"
means two different things and "Quick Share" is a protocol name, not an action
for a person. "Send to nearby device" describes the outcome.

If a single folder is selected, show the folder action first and disable the
file-only action; if files are selected, show the send action. Mixed selections
only enable **Send to nearby device** for the files (folders are not sent by
Quick Share in this product).

### Platform wiring

- **App-side entry points (prerequisite):** both actions need to open/activate
  the window and route into the existing state machine. Rune already exposes
  `App::on_service` (macOS `NSServices` with file URLs) and
  `App::on_open_files` / `App::on_open_url`; CLI flags such as
  `--send-files` / `--share-folder` can serve scripts and other launch paths.
  Headless script events can test both routes.
- **macOS Finder:** a real top-level **Share** submenu entry requires a Finder
  Share extension (`com.apple.share-services` appex) embedded in
  `Lanslice.app`, with its own sandbox/entitlements and signing. An
  `NSServices` entry (Finder → Services) can ship earlier via `Info.plist`
  `NSServices` + `App::on_service`; it enables the same two actions and can be
  given a keyboard shortcut in System Settings, but it lives under Services
  rather than Share. The Share extension should hand the selected file URLs to
  the host app through an app group / distributed notification.
- **Windows 11 File Explorer:** a sparse MSIX / `IExplorerCommand` context-menu
  handler registered under `Software\Classes\*\shell` / `Directory\shell`, or
  the Share contract, invoking `lanslice-gui.exe` with the selected paths.
- **Linux:** Nautilus/Nemo/Caja scripts or `nautilus-python` menu provider and
  Dolphin service menus; invoke the same CLI flags. Keep the scripts in the
  package so they remain inspectable and distro-neutral.

### Acceptance criteria

- Folder action: selected folder becomes the shared folder and sharing starts
  in one step; no stale previous share or send-only engine remains.
- Files action: selected files are staged (deduplicated, validated, max 200)
  and the Send tab opens ready to discover, without requiring a shared folder.
- Both actions bring the existing window to front instead of spawning a second
  engine; cold launch handles the payload from the first frame.
- Errors (folder missing, files unreadable, too many files) show the normal
  in-app notice, never a silent no-op.

## Other follow-ups

- Verify Quick Share send/receive against physical Android phones.
- Signed/notarized macOS release bundle and DMG, plus Windows/Linux packaging.
- Larger, hardware-tested throughput work on the Quick Share transport
  (chunking, zero-copy framing) once a phone is available to measure it.
