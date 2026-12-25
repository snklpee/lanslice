# 0006 — Install and update from the DMG

Status: accepted (2026-12-26). Product contract:
[SPEC.md — Installing and updating (macOS)](../../SPEC.md#installing-and-updating-macos).

## Decisions

- **The app offers the update itself.** The DMG holds only `Lanslice.app`.
  Double-clicking it on a read-only `/Volumes/` image (or an AppTranslocation
  path) offers to install or update the copy in Applications. The user no
  longer drags the app out or answers Finder's Replace prompt.
- **No Sparkle, no online update check.** The product makes no external
  requests, and nothing is published yet; an update feed would add a server
  and a trust anchor for no gain. The disk image the user opened is the update.
- **No `.pkg`.** A package needs an admin password and runs an installer
  wizard; a DMG the user already opened needs neither. The app writes only to
  the user's Applications folder or `/Applications`, and says so plainly if
  that folder is not writable.
- **Version comes from the bundle.** `LansliceVersion` in both Info.plists is
  compared as SemVer, pre-releases included, by a small local comparator (no
  new crate). Same version offers Open/Reinstall; an installed newer version
  offers Open Installed/Replace Anyway. Cancel or Esc starts nothing.
- **Staged, verified, then swapped.** A hidden 0700 folder beside the target
  receives a `ditto` copy; `codesign --verify --deep --strict` and matching
  bundle id/version must pass before any running copy is asked to quit
  (`terminate()`, 15 s, never force-kill). Rename moves the old app to a backup
  and the new app into place; a failed second rename restores the old app.
  Staging is removed on failure and the old app is reopened if it had quit.
- **Errors are one plain sentence** in an NSAlert, with the drag-to-Applications
  fallback when the folder is not writable. Paths are passed as arguments to
  `ditto`, `codesign`, `open` and `hdiutil`, never through a shell string. A
  detached `/bin/sh` helper with a fixed script waits for the app to exit and
  detaches the `/Volumes/` image.
