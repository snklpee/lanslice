<p align="center"><img src="web/assets/favicon.svg" width="88" alt=""></p>
<h1 align="center">Lanslice</h1>
<p align="center">Send files between Android and your Mac with Quick Share,<br>or share a folder with any device by QR code.<br>Both devices must be on the same local network.</p>
<p align="center">
  <a href="https://snklpee.github.io/lanslice/">Website</a> ·
  <a href="https://snklpee.github.io/lanslice/docs.html">Docs</a> ·
  <a href="https://github.com/snklpee/lanslice/releases">Download</a>
</p>
<p align="center"><a href="https://github.com/snklpee/lanslice/actions/workflows/ci.yml?query=event%3Apull_request"><img src="https://github.com/snklpee/lanslice/actions/workflows/ci.yml/badge.svg?event=pull_request" alt="Pull request CI status"></a></p>

![The Share link tab with a QR code and the shared folder's contents](site/img/link.png)

- **Quick Share, both ways.** Your Mac appears in an Android phone's share sheet,
  and you can send files back. Nothing to install on the phone.
- **A link for everything else.** Scan a QR code to browse, download and upload in
  one folder from any browser.
- **Runs in the background.** Menu bar icon, notifications, Finder's Share menu and
  a Control Center tile.
- **Stays on your network.** No cloud, no account, no internet requests.
- **Also a command.** `lanslice ~/Photos` shares a folder from the terminal.

> Status: pre-release. The latest published download is `0.2.0-alpha.9`, whose
> browser links use plain HTTP. The source tree is `0.2.0-alpha.10` in
> development; it adds self-signed HTTPS browser links and `lanslice control`.
> The Mac app on Apple silicon is tested with Android phones. Intel Macs,
> Windows and Linux are built but need testers.

## Install

### Download a release

The latest published release is `0.2.0-alpha.9`. The `0.2.0-alpha.10` source
tree is newer but has not been released yet.

On a Mac (macOS 13 or later), download the disk image for Apple silicon or Intel
from the [releases page](https://github.com/snklpee/lanslice/releases). Open it
and double-click **Lanslice**: the app's built-in installer offers to install
or update the copy in Applications, then ejects the disk image. The app isn't
notarized yet. If macOS blocks the first launch, allow it under
**System Settings → Privacy & Security → Open Anyway**; do not disable
Gatekeeper.

Windows and Linux archives are on the same page. Unpack the archive and run
`lanslice-gui` for the desktop app or `lanslice` for the command line. The Mac
command line is a separate archive. Nobody has tested the desktop app on
Windows or Linux yet.

### Install with curl

These commands install the newest published release; today that is
`0.2.0-alpha.9`. They verify the download against `SHA256SUMS` from the same
release and stop if the entry is missing or the checksum does not match. They
never use `sudo` or change Gatekeeper or quarantine settings.

Install the Mac app. The script downloads the right DMG, mounts it and opens
Lanslice so the app's built-in installer offers to put it in Applications:

```sh
installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --app
```

Install the command-line program on macOS or Linux. It goes to `~/.local/bin`
by default; `--dest DIR` chooses another directory and `--version VERSION`
pins a published release:

```sh
installer="$(curl -fsSL https://raw.githubusercontent.com/snklpee/lanslice/main/scripts/install.sh)" && bash -c "$installer" lanslice-install --cli
```

Neither command can install `0.2.0-alpha.10` until it is published; build from
source below to try it. `SHA256SUMS` is also on the releases page, and every
release file has a GitHub build attestation (`gh attestation verify FILE
--repo snklpee/lanslice`).

The [docs](https://snklpee.github.io/lanslice/docs.html) cover updating, every
feature, the command line and common problems.

## Build from source

The source tree is `0.2.0-alpha.10`. It adds self-signed HTTPS browser links
with a fresh SHA-256 fingerprint for each share, and `lanslice control` for
local JSON Lines automation (see [docs/CLI.md](docs/CLI.md)). The latest
published download is still `0.2.0-alpha.9`.

```sh
git clone https://github.com/snklpee/lanslice
cd lanslice
```

### Command line only

You need Rust 1.89+ and `protoc`. On Linux, also `pkg-config` and `libdbus-1-dev`.

```sh
cargo build --release -p lanslice   # target/release/lanslice
```

### Full desktop app

You need Rust 1.99+ and `protoc`. On Linux, also `pkg-config` and
`libdbus-1-dev`. On macOS, building the app also needs Xcode Command Line Tools
for the Share extension; the Control Center tile needs Xcode 26 (without it,
the app is built without the tile).

```sh
cargo build --release -p lanslice-gui       # target/release/lanslice-gui on Linux/Windows
bash gui/scripts/bundle-macos.sh --no-open  # dist/Lanslice.app on macOS
bash gui/scripts/package-macos.sh           # dist/Lanslice-<version>-<arch>.dmg on macOS
```

`cargo build --release` at the repository root builds only the CLI package;
the commands above select the CLI or the desktop app explicitly.

## Security

Lanslice is for networks you trust. Anyone who has a shared link can open that
folder while you are sharing. Browser links in the latest published download
(`0.2.0-alpha.9`) use plain HTTP. The `0.2.0-alpha.10` source replaces them with
HTTPS using a fresh self-signed certificate for every share and shows its
SHA-256 fingerprint on the sharing computer. Verify that fingerprint
independently before proceeding in the browser; if your browser cannot show it,
use a client that can verify the certificate or use Quick Share. Never install
a permanent trust exception. There is no plaintext fallback, and it is still
only for a trusted LAN. `lanslice control` is local JSON Lines over standard
input and output, not a network port; treat its output as private. Quick Share
transfers wait for your approval unless you mark a network as trusted. Please
[report vulnerabilities privately](SECURITY.md).

## Contributing

Issues and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).
Testing on Intel Macs, Windows, Linux and different Android phones helps most.

| Document | Contents |
| --- | --- |
| [SPEC.md](SPEC.md) | What the product does, including the HTTP API |
| [docs/CLI.md](docs/CLI.md) | Command line and the local JSON Lines control protocol |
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
