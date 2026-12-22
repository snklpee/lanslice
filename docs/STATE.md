# Project state

## Current outcome

- Version `0.2.0-alpha.1`: desktop background mode (menu bar icon, notifications
  with Accept/Decline and PIN, start at login, AC-only keep awake, Dock icon
  hidden while closed) and the desktop transfer card (always-visible
  Accept/Decline with 600 ms guard, live progress, Show in Finder) on branch
  `feat/background-mode`.
- Requirements: [SPEC.md — Background mode, notifications and start at login](../SPEC.md#background-mode-notifications-and-start-at-login-desktop-020)
  and [SPEC.md — Transfer card (desktop)](../SPEC.md#transfer-card-desktop).
- Rationale and trade-offs: [decision 0001](decisions/0001-background-mode.md)
  and [decision 0002](decisions/0002-transfer-card.md).

## Last verified

2026-12-22 on macOS 27.3 (arm64), working tree of `feat/background-mode`:

- Format, clippy, all CLI and GUI tests, `gui/scripts/verify.sh`, and the DMG build.
- Live, with a separately identified debug copy and a local Quick Share test
  sender: card with PIN and visible buttons, press inside the 600 ms guard
  ignored, accept, live progress, Show in Finder selecting exactly the received
  (renamed) files, decline, sender lost while waiting and mid-transfer, hidden
  transfer falling back to a normal banner, no banner while the card shows.
- Earlier in this alpha: login-style launch, close and reopen, quit on close,
  keep awake, `SMAppService` registration with ad-hoc signing.
- Independent review of each wave; findings fixed.

## Known gaps

- Not exercised: a physical Android phone, a real logout/login or reboot, real
  sleep/wake and Wi-Fi changes, and upgrade over an earlier installed build.
- Not exercised live: card on a second display or over a full-screen app, and
  grouped browser uploads (unit tests only).
- An interrupted Quick Share receive leaves its partial files in the folder
  (`rqs_lib` behaviour).
- macOS rejects notifications from a bundle in a temporary folder; test copies
  must run from an Applications folder.
- Linux and Windows desktop builds are unverified.
- Ad-hoc signed, not notarized; Gatekeeper may block downloaded copies.
- No git remote, so releases are local DMGs only.

## Next action

- Send a file from a physical Android phone to the installed 0.2.0-alpha.1 app, with the
  window closed, then again after sleep/wake and after a Wi-Fi change.
