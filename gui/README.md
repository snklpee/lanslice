# lanslice-gui

Optional native desktop control panel for `lanslice`, built with
[Rune](https://github.com/anomalyco/rune) (MIT, pinned git rev
`631845a64340073d0e45659867c8673816e50579`). The CLI is still the primary
interface; this crate drives the same share session and Quick Share engine.

## Build and run

Requires Rust 1.85+, `protoc` in `PATH` (for the Quick Share protobuf
definitions), and network access on the first build to fetch the pinned Rune git
dependency.

```sh
cargo run -p lanslice-gui
```

The GUI is currently verified on macOS only. Linux and Windows are untested.

## Using it

- **Settings** — pick the folder to share with the native folder dialog, and
  configure Quick Share device name, web port, per-file upload limit, read-only,
  include hidden files, and the Quick Share toggle. Changes apply the next time
  you press Start.
- **Start / Stop sharing** — while sharing, the window shows the QR code and
  URL with **Copy link** and **Open in browser**, plus a live listing of the
  shared folder with **Reveal** and **Refresh** actions.
- **Quick Share send** — discover nearby devices or show a QR code, choose a
  device, stage files, and watch the transfer PIN and progress (with cancel).
- **Read-only** disables uploads and Quick Share. Incoming Quick Share
  transfers are auto-accepted by the GUI.

## Settings file

Preferences are saved to the platform config path and reloaded on launch:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Application Support/lanslice/gui-settings.json` |
| Linux | `$XDG_CONFIG_HOME/lanslice/gui-settings.json` (falls back to `~/.config/...`) |
| Windows | `%APPDATA%\lanslice\gui-settings.json` |

## Headless snapshots

Render deterministic UI scenes to a PNG for visual checks, or run the bundled
verification script:

```sh
cargo run -p lanslice-gui -- --snap out.png --scene idle
cargo run -p lanslice-gui -- --snap out.png --scene sharing
cargo run -p lanslice-gui -- --snap out.png --scene send
bash gui/scripts/verify.sh /tmp/lanslice-gui-snapshots
```

Packaging notes for a macOS `.app` bundle live in [`PACKAGING.md`](PACKAGING.md).

## Limitations and follow-ups

- Real-device Quick Share transfers (send or receive) from the GUI are not yet
  verified on hardware with a physical Android phone.
- The GUI is unverified on Linux and Windows.
- Release packaging does not yet build a macOS `.app` bundle; `release.yml`
  still ships only the CLI binaries. A signed/notarised bundle can be added as
  a follow-up step once the GUI is hardware-tested.
