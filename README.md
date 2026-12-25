<p align="center"><img src="web/assets/favicon.svg" width="88" alt=""></p>
<h1 align="center">Lanslice</h1>
<p align="center">Send files between Android and your Mac with Quick Share,<br>or share a folder with any device by QR code.</p>
<p align="center">
  <a href="https://snklpee.github.io/lanslice/">Website</a> ·
  <a href="https://snklpee.github.io/lanslice/docs.html">Docs</a> ·
  <a href="https://github.com/snklpee/lanslice/releases">Download</a>
</p>
<p align="center"><a href="https://github.com/snklpee/lanslice/actions/workflows/ci.yml"><img src="https://github.com/snklpee/lanslice/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a></p>

![The Share link tab with a QR code and the shared folder's contents](site/img/link.png)

- **Quick Share, both ways.** Your Mac appears in an Android phone's share sheet,
  and you can send files back. Nothing to install on the phone.
- **A link for everything else.** Scan a QR code to browse, download and upload in
  one folder from any browser.
- **Runs in the background.** Menu bar icon, notifications, Finder's Share menu and
  a Control Center tile.
- **Stays on your network.** No cloud, no account, no internet requests.
- **Also a command.** `lanslice ~/Photos` shares a folder from the terminal.

> Status: pre-release, `0.2.0-alpha.9`. The Mac app on Apple silicon is tested with
> Android phones. Intel Macs, Windows and Linux are built but need testers.

## Install

Download the disk image for your Mac from the
[releases page](https://github.com/snklpee/lanslice/releases) (macOS 13 or later),
open it and double-click **Lanslice**. The app isn't notarized yet, so macOS blocks
the first launch: allow it under **System Settings → Privacy & Security → Open
Anyway**. Windows and Linux archives are on the same page.

The [docs](https://snklpee.github.io/lanslice/docs.html) cover updating, every
feature, the command line and common problems.

## Build from source

You need Rust 1.99+ (1.89+ for the command line alone) and `protoc`. On Linux, also `pkg-config` and `libdbus-1-dev`.

```sh
cargo build --release               # target/release/lanslice
bash gui/scripts/package-macos.sh   # Mac disk image in dist/
```

The Control Center tile needs Xcode 26; without it the app is built without the tile.

## Security

Lanslice is for networks you trust. Anyone who has a shared link can open that
folder while you are sharing, and browser traffic is plain HTTP. Quick Share
transfers wait for your approval unless you mark a network as trusted. Please
[report vulnerabilities privately](SECURITY.md).

## Contributing

Issues and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).
Testing on Intel Macs, Windows, Linux and different Android phones helps most.

| Document | Contents |
| --- | --- |
| [SPEC.md](SPEC.md) | What the product does, including the HTTP API |
| [gui/README.md](gui/README.md) | The desktop app in detail |
| [docs/decisions/](docs/decisions/) | Why things are the way they are |
| [ROADMAP.md](ROADMAP.md) | Possible future work |
| [docs/similar-projects.md](docs/similar-projects.md) | Alternatives, and how they differ |

## Credits

- [rqs_lib](https://github.com/asulwer/rquickshare) by asulwer, from
  [RQuickShare](https://github.com/Martichou/rquickshare) by Martin André, speaks
  the Quick Share protocol. RQuickShare builds on
  [NearDrop](https://github.com/grishka/NearDrop) by grishka.
- [Rune](https://github.com/anomalyco/rune) draws the desktop app.
- [Manrope](https://github.com/sharanda/manrope) and
  [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) are the typefaces.
- [THIRD_PARTY.md](THIRD_PARTY.md) lists the rest, with
  [full licence texts](THIRD_PARTY_LICENSES.txt).

Quick Share, its logo and Android belong to Google LLC, which keeps all rights to
them. Lanslice uses the logo only to show what it works with. It is not made,
sponsored or endorsed by Google, and the logo will be removed if Google asks.

## Licence

[GPL-3.0-only](LICENSE), because the Quick Share engine is GPL-3.0.
