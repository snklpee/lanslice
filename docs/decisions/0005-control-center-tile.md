# 0005 — Control Center tile (macOS 26+)

Status: accepted (2026-12-25). Product contract:
[SPEC.md — Control Center tile](../../SPEC.md#control-center-tile-desktop).

## Decisions

- **WidgetKit `ControlWidget`** in a sandboxed extension; nothing else can add a
  tile. macOS offers it by default and only the user can place it.
- **Ad-hoc signing is enough.** `chronod` logs "Requested to add extension, but
  purging instead because we shouldn't cache it" for every new third-party
  extension. That is not a refusal: it asks the extension for its tiles when the
  user opens **Edit Controls**. Tested with an ad-hoc and a certificate-signed
  copy; both could be added and pressed. Do not sign with a personal
  certificate: it puts the holder's email in the app.
- **Files plus an empty notification, not an app group,** which needs a team ID.
  The sandbox exception covers only the `control` folder. A request can only ask
  for on or off, expires after 15 s, and goes through the header switch's rules.
- **A separate reload helper** keeps WidgetKit out of the app's memory. It must
  be in `Contents/MacOS` to count as part of the app.
- **Built with `swiftc` plus Xcode's `appintentsmetadataprocessor`.** Without
  that metadata the button does nothing. Without Xcode and a macOS 26 SDK the
  bundle script warns and leaves the tile out.
- **The tile uses the Quick Share mark, one colour** (user request, 2026-12-26),
  redrawn as a custom symbol by `make-symbol.swift` because tiles accept only
  symbols. The mark belongs to Google. The owner decided on 2026-12-26 to keep it
  in public builds with credit, and to remove it if Google asks (THIRD_PARTY.md).
- **On a non-Retina display tile icons sit about 1 px low.** Apple's own tiles
  do too (0.7-1.4 px in a user screenshot; ours was 1.4). The symbol size of 88
  removes our share of the rounding; the rest is Control Center's.
- **The Settings switch registers and unregisters the extension** (`pluginkit
  -a`/`-r`). Control Center ignores the enabled mark (`-e ignore`) for tiles, as
  a user test on 2026-12-26 showed. macOS registers the app again by itself, so
  the choice is saved and applied at each start and 15 s later.
  It unregisters until none is left: a copy on a mounted disk image otherwise
  takes the removed one's place.
