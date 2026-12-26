# Project state

## Current outcome

- Alpha.10 in development. HTTPS replaces the original plaintext LAN contract
  ([decision 0009](decisions/0009-https.md)). See [CLI control](CLI.md) and verification below. Alpha.9 remains the public build.

- Version `0.2.0-alpha.9` is the first public release: repository, CI, website and
  draft-then-publish releases ([decision 0008](decisions/0008-public-repository.md)).
- Version `0.2.0-alpha.8` hardens saved settings across updates
  ([decision 0007](decisions/0007-settings-across-versions.md)).
- Version `0.2.0-alpha.7` updates itself when opened from its DMG
  ([decision 0006](decisions/0006-update-from-dmg.md)) and makes the Settings
  switch really hide the Control Center tile.
- Version `0.2.0-alpha.6` sized the tile symbol so it stays centred.
- Version `0.2.0-alpha.5` drew the tile with a one-colour Quick Share mark.
- Version `0.2.0-alpha.4` added an optional Control Center tile
  ([decision 0005](decisions/0005-control-center-tile.md)).
- Version `0.2.0-alpha.3` made the idle desktop app event-driven: about a tenth
  of the CPU time and energy, same memory when fresh ([decision 0004](decisions/0004-event-driven-idle.md)).
- Version `0.2.0-alpha.2` added a macOS Share menu entry, a Quick Share switch in
  the header, a smaller Settings button and the system's window buttons.
- Since `0.2.0-alpha.1`: desktop background mode (menu bar icon, notifications
  with Accept/Decline and PIN, start at login, AC-only keep awake, Dock icon
  hidden while closed) and the desktop transfer card (always-visible
  Accept/Decline with 600 ms guard, live progress, Show in Finder). Merged to
  `main` on 2026-12-22 after the user tested alpha.2.
- Requirements: [SPEC.md — Background mode, notifications and start at login](../SPEC.md#background-mode-notifications-and-start-at-login-desktop-020)
  and [SPEC.md — Transfer card (desktop)](../SPEC.md#transfer-card-desktop).
- Rationale and trade-offs: [decision 0001](decisions/0001-background-mode.md),
  [decision 0002](decisions/0002-transfer-card.md)
  and [decision 0003](decisions/0003-share-menu.md).

## Last verified

2026-12-26, alpha.10 local macOS work on feat/https-control after merging
dependency PRs 1–3 upstream. Workspace tests 284 passed, 2 ignored. Formatting,
Clippy, licence check, GUI debug scenes, website build and ShellCheck passed.
Live loopback CLI verified TLS rotation, fingerprint, plaintext rejection,
token gating and transfers. Tested alpha.9 CLI installation in a temporary
directory. CI runs on PRs and manual dispatch. Run it on main before tagging.

2026-12-26, alpha.9: CI green on GitHub (macOS, Linux, Windows); release built by
the tag workflow, checksums and attestations verified, Apple silicon CLI served a
folder, and the app from the DMG started under a test ID. Not tried: first launch
of a browser-downloaded DMG through Gatekeeper, Intel, Windows and Linux builds.

2026-12-26, alpha.8: all checks; the installed alpha.7 updated from an alpha.8 DMG
under a test ID kept every setting (all changed from their defaults), and a change
made just before quitting was saved. A stand-in app's login item stayed enabled
when a different ad-hoc build replaced it.

2026-12-26, alpha.7: all checks; live update from a DMG with a test app under its
own ID (old copy closed, swapped, reopened, DMG ejected; unwritable folder left
the old version in place); saved tile choice lists and unlists the extension.
Not verified: pressing Cancel in the update prompt (simulated input does not
reach it), and whether macOS asks for App Management in the real /Applications.

2026-12-25, alpha.4: all checks; ad-hoc tile added and pressed by the user with
a stand-in app; the release build under a test ID answered simulated tile
requests (off, on, cold start without a window, Read-only refusal, quit).
Not yet seen together: the real tile driving the installed app.

2026-12-25 on macOS 27.3 (arm64), branch `feat/idle-and-control-center`:
format, clippy, all tests, `verify.sh`, independent review with fixes, the
side-by-side measurements in decision 0004, and live loopback receives (card
timing, trusted auto-accept, identical file).

2026-12-22 on macOS 27.3 (arm64), before the merge to `main`:

- Format, clippy, all CLI and GUI tests, `gui/scripts/verify.sh`, and the DMG build.
- Live, with a separately identified debug copy and a local Quick Share test
  sender: card with PIN and visible buttons, press inside the 600 ms guard
  ignored, accept, live progress, Show in Finder selecting exactly the received
  (renamed) files, decline, sender lost while waiting and mid-transfer, hidden
  transfer falling back to a normal banner, no banner while the card shows.
- Earlier in this alpha: login-style launch, close and reopen, quit on close,
  keep awake, `SMAppService` registration with ad-hoc signing.
- For alpha.2, live with an ad-hoc signed test copy: Share entry offered for files
  only, cold start, running, and windowless background instances; names with
  spaces, unknown types, folders refused; header switch; grey buttons without
  focus. Driven through `NSSharingService`, not by clicking in Finder.
- Independent review of each wave; findings fixed.

## Known gaps

- For alpha.3, not exercised: a phone finding the Mac after it was idle for
  minutes (announcements are now 30 s apart), and a real Wi-Fi change reaching
  the new network watcher.
- Receiving from and sending to a physical Android phone works; not exercised: a
  real logout/login or reboot, real
  sleep/wake and Wi-Fi changes, and upgrade over an earlier installed build.
- Not exercised live: card on a second display or over a full-screen app, and
  grouped browser uploads (unit tests only).
- An interrupted Quick Share receive leaves its partial files in the folder
  (`rqs_lib` behaviour).
- Receiving from a phone over Wi-Fi is limited by packet loss, not by our code
  (measured 2026-12-22, phone and Mac on one 5 GHz router). Loopback Quick Share
  receive reaches ~800 MB/s; Mac to phone holds ~40 MB/s; phone to Mac swings
  between 3 and 42 MB/s because each loss makes the phone's single TCP connection
  back off. A smaller receive window did not help. Browser test uploads, median
  of 5: 1 connection 9.8 MB/s, 2: 16, 4: 20, 8: 23.5. Quick Share uses one
  connection chosen by the sender, so only browser uploads could be split.
- Not exercised live: full screen with the system's window buttons, and sharing
  files during an outgoing transfer (unit test only).
- macOS rejects notifications from a bundle in a temporary folder; test copies
  must run from an Applications folder.
- Linux and Windows desktop builds are unverified.
- Ad-hoc signed, not notarized; Gatekeeper may block downloaded copies.

## Next action

- Verify alpha.10 with Android hardware and real browser certificate prompts.
  Check the live installer and source docs after merge.
  No alpha.10 release has been published.

- Notarization deferred by the owner
  ([RELEASING.md](RELEASING.md#notarization)).
- Speed work is paused at the user's request. To resume: repeat a phone transfer
  with the Mac on Ethernet to see whether the router to
  Mac Wi-Fi leg causes the loss. Then decide on parallel browser uploads.
- Receive with the window closed, after sleep/wake and after a Wi-Fi change.
