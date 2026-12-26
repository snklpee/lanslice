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
- Upstream lineage: a fork of
  [Martichou/rquickshare](https://github.com/Martichou/rquickshare) by Martin André,
  which credits the protocol research in
  [NearDrop](https://github.com/grishka/NearDrop) by grishka.
- Because this dependency is GPL-3.0, `lanslice` is distributed under
  GPL-3.0-only. The full licence text is in [`LICENSE`](LICENSE).

## Browser transport

Hyper and hyper-util serve HTTP over tokio-rustls and rustls with ring.
rcgen creates the session certificate and RustCrypto sha2 computes the
fingerprint. See [licence texts](THIRD_PARTY_LICENSES.txt).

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

## Quick Share name and logo

Quick Share, its logo and Android are trademarks of Google LLC. Google keeps all
rights to them; the GPL licence of this project does not cover them.

The macOS Control Center tile shows a one-colour redrawing of the Quick Share logo
(`gui/control-extension/Assets.xcassets/QuickShare.symbolset`), only to tell people
which feature the tile switches. Lanslice is not made, sponsored or endorsed by
Google. If Google asks for the logo to be removed, it will be: please
[open an issue](https://github.com/snklpee/lanslice/issues).

If you distribute a modified version, decide for yourself whether you may use it.

## Everything else

[`THIRD_PARTY_LICENSES.txt`](THIRD_PARTY_LICENSES.txt) lists every Rust crate in the
binaries with its licence text, plus the fonts and the notices Rune ships. It is
included in every download. `scripts/licenses.sh` generates it, and CI rejects
dependencies whose licence cannot be combined with GPL-3.0 (`deny.toml`).
