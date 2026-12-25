# 0007: Settings across versions

Date: 2026-12-26. Requested by the user after updating to alpha.7.

## Decision

- `gui-settings.json` stays one plain JSON file outside the app, so replacing the
  app never touches it. No version number: every field has a default, and
  `settings.rs` tests load files as earlier releases wrote them.
- Each value is read on its own. A bad one resets only itself. The file is copied to
  `gui-settings.json.bak` (then `.bak2`, …) and the user is told which values were reset.
- Saving starts from the file's current contents, so an older version keeps
  settings it does not know. Alpha.7 and earlier still drop them.
- Saves are flushed and renamed into place. There is no direct-write fallback; a
  failed save leaves the old file and shows a banner.
- Unsaved changes are written on quit, which the DMG updater triggers.
- Start at login and the Share menu choice stay with macOS only. A stand-in app
  showed that the login item stays enabled when an ad-hoc signed app is replaced
  by a different build, and the Share menu choice survived the alpha updates.

## Rules for new settings

Give the field a default, never change the type or meaning of an existing name
(add a new name and migrate), and add it to the `ALPHA_7`-style fixtures.

## Not carried over

Permissions macOS ties to the code signature (Local Network, possibly
notifications) may be asked again, because ad-hoc signatures change every build.
