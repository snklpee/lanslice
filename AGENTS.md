# Agent guide

`lanslice` shares one local folder over a token-scoped LAN web server (QR link) and native Android Quick Share (mDNS/TCP/QR on macOS; experimental BLE only on Linux/Windows). Rust workspace: root `lanslice` crate plus optional Rune desktop GUI in `gui/`.

## Start here

- Current state, known gaps and next action: [docs/STATE.md](docs/STATE.md). Decision records: [docs/decisions/](docs/decisions/).

## Repo map

- `src/` — CLI and backend library: `web/` (Axum router, path validation, uploads/downloads), `session.rs` (share lifecycle), `quick.rs` (Quick Share receive/send, approval policy), `net.rs`, `stats.rs`, `qr.rs`, `cli.rs`, `app.rs`.
- `web/` — vanilla static frontend embedded in the binary (`index.html`, `assets/app.css`, `assets/app.js`, fonts, `favicon.svg`). No build step.
- `gui/` — Rune desktop app (`lanslice-gui`): `src/main.rs` (app/scenes/events), `backend.rs` (Tokio runtime, receiver, share session, stats), `settings.rs`, `theme.rs`, `notify.rs` (notifications), `card.rs` (transfer card), `platform.rs` (login item, launch detection, App Nap, keep awake), `tray.rs` (menu bar), `ui*.rs`. `gui/scripts/` holds bundle/package/verify scripts and snapshot input scripts. `gui/README.md` and `gui/REDESIGN.md` document UX; `gui/PACKAGING.md` covers macOS bundles/DMG.
- `tests/` — integration tests (`web_api.rs`, `session.rs`); most units live in `#[cfg(test)]` modules.
- `docs/` — project state (`STATE.md`) and decision records (`decisions/`).
- `SPEC.md` — authoritative product/API/UX contract; `README.md` user docs; `ROADMAP.md` future work; `THIRD_PARTY.md` attribution/licences.
- `.github/workflows/` — CI (`ci.yml`) desktop and CLI release (`release.yml`) and the website (`pages.yml`, from `site/`). `scripts/` holds the version, release notes and licence tools. `dist/` and `target/` are ignored build outputs.

## Versioning

- Follow [SemVer](https://semver.org/): patch = fixes, minor = compatible features, major = breaking changes. In `0.y.z`, breaking changes bump the minor.
- Public surface: CLI flags and output, HTTP API, settings files, and the crate API.
- Pre-releases use `-alpha.N`, `-beta.N`, `-rc.N`. The current line is the `0.2.0` alpha, so new work bumps `alpha.N`, not the minor.
- A published version is never rebuilt with different contents.
- The version is held in `Cargo.toml`, `gui/Cargo.toml`, the `lanslice` and `lanslice-gui` entries in `Cargo.lock`, README's status line, a `CHANGELOG.md` section, the SPEC API example, and the `gui/scripts/bundle-macos.sh` fallback; release tags are `v<version>` and must match both crates.

## Build and test

Prerequisites: Rust 1.99+ (1.89+ for the CLI alone), `protoc` in `PATH` (or `/opt/homebrew/bin/protoc`), and network access on the first build for pinned `rqs_lib` and Rune git dependencies.

```sh
cargo fmt --all --check
cargo clippy --locked -p lanslice --all-targets -- -D warnings
cargo test --locked -p lanslice --all-targets

cargo check --locked -p lanslice-gui
cargo clippy --locked -p lanslice-gui --all-targets -- -D warnings
cargo test --locked -p lanslice-gui
```

Releases: follow [docs/RELEASING.md](docs/RELEASING.md). A pushed `v*` tag builds a draft release; publishing it is a separate step that needs the owner's approval. A manual Release run only builds. After changing dependencies run `scripts/licenses.sh`.

Release CLI: `cargo build --release` → `target/release/lanslice`.

macOS app:

```sh
bash gui/scripts/bundle-macos.sh --no-open   # dist/Lanslice.app, ad-hoc signed; build only
bash gui/scripts/package-macos.sh          # release build + dist/Lanslice-<version>-<arch>.dmg
```

## Security invariants (do not weaken)

- Every web route lives under `/s/<token>/` (22 base64url chars from 16 random bytes). Requests without the exact token get 404; the QR/URL is effectively the password. HTTPS on a trusted LAN only — no plaintext fallback, no cloud/account, no external requests.
- Expose only the chosen directory. Server-side path validation must reject traversal, absolute paths, backslashes, control chars, invalid/Windows-reserved names, `.lanslice-*` reserved names, symlinks, and special files. Dotfiles stay hidden unless `--include-hidden`; symlinks and reserved names are never served even then.
- Uploads are streamed raw-body `PUT`s and never overwrite: collisions become `name (1).ext`. Enforce upload size limits and read-only mode (`--read-only` disables browser uploads and Quick Share receive).
- Keep response headers intact: `nosniff`, `no-referrer`, `X-Frame-Options: DENY`, `no-store`, and the strict self-only CSP. Web assets must stay inline-script/style free with zero external requests; never build DOM from server strings with `innerHTML`.
- Quick Share incoming transfers are never auto-accepted by default: queue an approval showing sender, files, size, and PIN. Auto-accept is allowed only when the current IPv4 network matches the persisted `trusted_networks` CIDR list. Never persist `--yes` semantics as a GUI default. Notification **Accept** must require an explicit action press (never a default or dismiss) and show sender, files, size and PIN. The desktop transfer card follows the same Accept rule, plus a 600 ms guard after it appears or changes request so an earlier click cannot accept. Saved absolute paths stay in memory only and never reach web clients.
- Do not silently add web-access token or approval bypasses, and keep `tests/web_api.rs` coverage for token gating, traversal/symlink denial, upload rename/limit/read-only, range downloads, and headers.
- On macOS `rqs_lib` must stay without the `experimental` BLE feature (mDNS/TCP/QR only) so CoreBluetooth cannot block startup; only non-macOS enables it. Keep `NSLocalNetworkUsageDescription` in the bundle.
- macOS packages are ad-hoc signed unless `LANSLICE_SIGN_IDENTITY` is set; never claim notarization until a release was notarized.
- Keep the Quick Share trademark notice wherever the logo or name is presented as a feature (README, THIRD_PARTY.md, website).

## GUI smoke checks

Use the debug binary for snapshots. Release builds can ignore Rune tooling flags and open a real window with networking enabled.

```sh
cargo build -p lanslice-gui
bash gui/scripts/verify.sh   # expects target/debug/lanslice-gui; default output under $TMPDIR
./target/debug/lanslice-gui --list-scenes
cargo run -p lanslice-gui -- --snap out.png --scene idle --at 0.6 --settle
cargo run -p lanslice-gui -- --tree out.json --scene settings --at 0.6 --settle
```

`verify.sh` renders all ten scenes (`idle`, `send`, `sharing`, `activity`, `onboarding`, `settings`, `trusted`, `incoming`, `midnight`, `ocean`) as PNG + accessibility tree, tall variants, `gui/scripts/smoke.json` (Quick Share tab + focus `device-name`), hover/drag-hover states, menu, header and folder Settings dispatch, and Settings section tabs including `gui/scripts/settings-background.json` (Background tab). Headless snapshots do not cover real windows, native file dialogs, Finder drag-and-drop, or live device transfers. Verify GUI changes on macOS; Linux/Windows are untested, and real Android Quick Share transfers still need hardware validation.
