# Third-party notices

`lanslice` is licensed GPL-3.0-only. It bundles or links the following
components. All are compatible with that licence.

## Quick Share engine

**[rqs_lib](https://github.com/asulwer/rquickshare)** — pinned to commit
`8746139580ce46376f6dc635fc2737c4569653bf` of `asulwer/rquickshare`.

- Licence: GPL-3.0
- Used for: UKEY2 handshake, Quick Share protobuf messages, mDNS
  advertisement/discovery, QR discovery handshake, BLE (Linux/Windows),
  transfer transport.
- Upstream lineage: derived from
  [Martichou/rquickshare](https://github.com/Martichou/rquickshare), which is
  itself derived from Google's published Nearby/Quick Share protocol work.
- Because this dependency is GPL-3.0, `lanslice` is distributed under
  GPL-3.0-only. The full licence text is in [`LICENSE`](LICENSE).

## GUI toolkit

**[Rune](https://github.com/anomalyco/rune)** — pinned to commit
`631845a64340073d0e45659867c8673816e50579` of `anomalyco/rune`.

- Licence: MIT
- Used by: the optional `lanslice-gui` workspace member (`gui/`), the native
  desktop control panel. Not linked into the `lanslice` CLI binary.
- MIT is compatible with the project's GPL-3.0-only licence.

## Fonts

Bundled as WOFF2 in `web/assets/fonts/` and embedded into the binary.

| Font | Licence | File |
| --- | --- | --- |
| Manrope | SIL Open Font License 1.1 | `Manrope-OFL.txt` |
| JetBrains Mono | SIL Open Font License 1.1 | `JetBrainsMono-OFL.txt` |

Both are served locally; the page makes no external font requests.

## Rust crates

A complete, version-pinned list is in `Cargo.lock`. The direct dependencies and
their licences:

| Crate | Licence | Purpose |
| --- | --- | --- |
| axum | MIT | HTTP server |
| tokio / tokio-util | MIT | async runtime, streaming |
| clap | MIT OR Apache-2.0 | CLI parsing |
| qrcode | MIT OR Apache-2.0 | terminal QR rendering |
| serde / serde_json | MIT OR Apache-2.0 | JSON API |
| anyhow | MIT OR Apache-2.0 | error context |
| base64 | MIT OR Apache-2.0 | token encoding |
| getrandom | MIT OR Apache-2.0 | token entropy |
| hostname | MIT | default device name |
| if-addrs | MIT | LAN address discovery |
| mime_guess | MIT | static asset content types |
| percent-encoding | MIT OR Apache-2.0 | `Content-Disposition` encoding |
| futures-util | MIT OR Apache-2.0 | stream adapters |
| tracing-subscriber | MIT | `--verbose` logging |
| rune (git, see above) | MIT | optional `lanslice-gui` desktop app |
| rune-notify (git, part of Rune) | MIT | desktop notifications in `lanslice-gui` |
| objc2 | MIT | macOS Objective-C bindings in `lanslice-gui` |
| objc2-foundation | MIT | macOS Foundation bindings in `lanslice-gui` |
| block2 | MIT | Objective-C block support for macOS platform integration |

Run `cargo deny check licenses` (or `cargo about`) before a release to
regenerate this list mechanically.
