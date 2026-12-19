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

## Self-hostable sync server / relay (backlog)

Goal: optional, user-configurable sync server/relay support so files can be
shared with devices that are **not on the same local network**, without giving
up the default host-only LAN/offline behavior. This is future work and is not
part of the current build; direct LAN sharing and Quick Share stay the default
and should remain fully usable with no server configured.

### Shape of the feature

- **Configurable server:** host/URL, TLS settings, optional account or workspace
  name, and per-device credentials entered in Settings → Advanced (or a
  dedicated Relay/Sync section later). No hard-coded hosted service; bundle
  documentation and deployment manifests for running the relay yourself.
- **MFA-authenticated access:** account/login protection suitable for exposing
  a relay to the internet — at least TOTP or WebAuthn/passkeys, recovery codes,
  per-device sessions that can be revoked, and clear re-auth/expiry behavior.
  Avoid putting long-lived shared secrets in URLs; use short-lived capability
  tokens plus sender/receiver confirmation where practical.
- **Self-hostable relay server:** a small server component (standalone binary
  or container) with storage quotas, session/expiry policy, and auditable
  logs. Keep transport/relay code separable from the CLI/GUI so operators can
  deploy it behind a reverse proxy.
- **Resumable transfers:** chunked, content-addressed upload/download with
  checksums, retry/backoff, and resume across app restarts and network
  changes. A receiver should be able to fetch only what it needs and verify
  every chunk before finalizing a file; interrupted downloads/upload sessions
  should not require starting from zero.
- **LAN-first routing:** when sender and receiver are on the same network,
  prefer direct local transfer (browser/Quick Share) and use the relay only for
  cross-network sharing. Explicitly show whether a transfer is local or via
  the relay, with relay progress/queue status separate from local transfers.
- **Privacy posture:** prefer client-side end-to-end encryption for stored
  chunks and metadata minimization so a self-hosted relay sees ciphertext and
  only the routing/account data it needs; document key exchange, recovery, and
  what the server operator can observe. Make relay use opt-in per share and
  give a clear off switch.

### Throughput expectation and limitations

Relay transfers are inherently bounded by the slowest hop in the path: the
self-hosted relay server's bandwidth/disk, the sender's internet uplink, and
the receiver's internet downlink (plus any reverse-proxy or storage limits on
the relay). They will not approach same-LAN Quick Share throughput. The UI
should set expectations honestly (show measured speed/ETA and the limiting
server state when known) and allow pausing/cancelling/resuming without
blocking local sharing.

### Acceptance criteria

- Sharing works on the local network with relay disabled and no server
  configured; existing LAN behavior is unchanged.
- An operator can self-host the relay from documented steps and configure the
  app to use it with TLS + MFA-protected access.
- Interrupted relay uploads/downloads resume correctly after reconnect or app
  restart, with checksum verification and no corrupt partial files exposed.
- Revoking a device/session or wrong MFA credentials fails closed with clear
  errors; expired shares stop working.
- Cross-network shares are opt-in, visibly labeled as relayed, and tested with
  a physical remote receiver; local-network shares continue to use the direct
  path.

## Other follow-ups

- Verify Quick Share send/receive against physical Android phones.
- Developer ID signing and notarization for the macOS DMG, plus native Windows and Linux installers.
- Larger, hardware-tested throughput work on the Quick Share transport
  (chunking, zero-copy framing) once a phone is available to measure it.
