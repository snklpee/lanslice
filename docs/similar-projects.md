# Similar projects

Compared on 2026-12-16; details may have changed since.
| Project | Platform | Direction | Phone app | Transport | UI | Licence | Activity |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **lanslice** | macOS/Linux/Windows | Send + receive | None | LAN HTTPS + Quick Share mDNS/QR | CLI + web | GPL-3.0 | New |
| [NearDrop](https://github.com/grishka/NearDrop) | macOS | Receive + send (QR) | None | mDNS/TCP | GUI | Unlicense | Active, slow (v2.2.2, 2026-09-19) |
| [open-quickshare](https://github.com/ignotusbucius/open-quickshare) | Linux | Send + receive | None | BLE, LAN, Wi-Fi Direct | GUI + D-Bus | GPL-3.0 | Very active, young (v0.21.0, 2026-12-15) |
| [RQuickShare](https://github.com/Martichou/rquickshare) | Linux | Send + receive | None | LAN/mDNS | GUI | GPL-3.0 | Stale (v0.11.5, 2025-02-26) |
| [Packet](https://github.com/nozwock/packet) | Linux | Send + receive | None | LAN/mDNS | GTK4 GUI | GPL-3.0 | Maintained (0.7.3, 2026-10-02) |
| [LocalSend](https://github.com/localsend/localsend) | All | Send + receive | **Both ends** | LAN HTTPS | GUI | Apache-2.0 | Very active (v1.19.1, 2026-12-12) |
| [qrcp](https://github.com/claudiodangelis/qrcp) | CLI, all | Transfer via QR | Browser | LAN HTTP | CLI | MIT | Slow |
| [copyparty](https://github.com/9001/copyparty) | CLI, all | Send + receive | Browser | LAN HTTP | CLI + web | MIT | Very active |
| [Nearby Sharing CLI](https://github.com/nearby-sharing/cli) | .NET CLI | Send only | Both ends | Microsoft Project Rome | CLI | GPL-3.0 | Idle (2026-06-28) |

The browser-only tools already solve "move a file to a phone". None of them also
speak Quick Share, and the Quick Share tools are GUI-first and single-platform.
`lanslice` is the combination: one headless binary, both paths, one folder.
