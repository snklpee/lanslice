# 0003 — Share menu entry and native window buttons (macOS)

Status: accepted (2026-12-22). Product contract:
[SPEC.md — Quick Share switch and Share menu](../../SPEC.md#quick-share-switch-and-share-menu-desktop).

## Decisions

- **Share extension, not a Finder Sync or Services entry.** Only a
  `com.apple.share-services` extension appears under **Share…**.
- **A small Swift helper** compiled by `swiftc` in `bundle-macos.sh`; no Xcode
  project. macOS requires an `NSViewController` principal class even with nothing
  to show; a plain `NSExtensionRequestHandling` object crashes in ShareKit.
- **Hand-over through the normal open-files event** (`NSWorkspace.open` →
  `App::on_open_files`). No URL scheme, because any web page could open one with
  chosen paths, and no app group, because that needs a developer team ID.
- **`CFBundleDocumentTypes` with rank `None`.** Without a claim the sandboxed
  caller gets `kLSAppDoesNotClaimTypeErr` (-10820).
- **Off until the user turns it on.** macOS leaves new extensions off. Our switch
  runs `pluginkit -e use|ignore` only on a press and shows what macOS reports.
- **System window buttons on macOS.** The self-drawn circles kept their colour
  without focus and lacked the system's hover symbols and menus.

## Testing notes

- `NSSharingService.sharingServices(forItems:)` lists and runs the entry without
  clicking in Finder.
- `LSEnvironment` cannot override `HOME`. Launch a test copy's executable directly
  with `HOME` set, or it uses the real settings.
