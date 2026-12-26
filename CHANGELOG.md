# Changelog

Versions follow [SemVer](https://semver.org/). Pre-releases can still change.

## 0.2.0-alpha.10 (unreleased)

- Browser links now use HTTPS. Check the self-signed certificate fingerprint
  against the sharing computer before opening a link.
- Added local JSON Lines control for front ends and automation.
- Expanded source build and installation instructions.

## 0.2.0-alpha.9 (2026-12-26)

The first public release. Lanslice sends and receives files with Android's Quick
Share and shares a folder with any browser by QR code, all on your own network.

**What's in the Mac app**

- Receive from and send to Android phones, with a PIN to compare and your approval
  for each transfer
- Share a folder by QR code, with browsing, downloads and uploads
- Keeps receiving in the menu bar, with notifications and a card that shows progress
- Finder's Share menu, a Control Center tile (macOS 26 or later) and start at login
- Updates itself from a newer disk image and keeps your settings

**Before you install**

- The app isn't notarized. macOS blocks the first launch: allow it under **System
  Settings → Privacy & Security → Open Anyway**.
- The Mac app on Apple silicon is tested with Android phones. The Intel, Windows and
  Linux builds have not been tried by hand, so please report how they work.
- The command-line program is a separate download for Macs, and included in the
  Windows and Linux archives.
