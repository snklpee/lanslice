# 0001 — Background mode, notifications and start at login

Status: accepted (2026-12-22). Product contract:
[SPEC.md — Background mode](../../SPEC.md#background-mode-notifications-and-start-at-login-desktop-020).

## Context

Lanslice should stay reachable for Quick Share receive and an active share link
without keeping a window open, while still requiring approval for untrusted
senders. macOS is the verified target; other platforms use the same code where
Rune supports it and are untested.

## Decisions

- **One process, no daemon.** Closing the window keeps the existing app process
  alive via Rune's `keep_running`; there is no separate background daemon or
  IPC surface to keep in sync.
- **Main-app login item, no LaunchAgent.** Start at login uses `SMAppService`
  for the main app. A login launch is detected from the Apple event and starts
  without a window or Dock icon. The OS login item is the only source of truth
  and is not stored in `gui-settings.json`.
- **AC-only keep awake.** `caffeinate -s` prevents idle sleep on AC power while
  receiving is on; the display may sleep. A sleeping or lid-closed Mac is not
  visible to other devices.
- **Approval stays explicit.** A waiting-transfer notification shows sender,
  files, size, and PIN with Accept/Decline buttons; only an explicit Accept
  press accepts, and dismissing does nothing. Background mode never broadens
  the trusted-network auto-accept rule.
- **User-chosen defaults.** Keep awake is opt-in; notifications offer explicit
  Accept/Decline buttons; the Dock icon is hidden only while the window is
  closed.

## Alternatives and trade-offs

- A separate LaunchAgent daemon would survive crashes and be independent of the
  GUI, but duplicates backend state, settings, and approval UI.
- Setting `LSUIElement` statically would hide the Dock icon permanently, so the
  icon is toggled at runtime instead.
- Keeping the Mac awake on battery would hurt battery life, so keep awake is
  AC-only and opt-in.
