# Contributing

Bug reports, device test results, docs fixes and code are all welcome. For a larger
change, please open an issue first so we can agree on the direction.

## Reporting how it works for you

Say which computer, system version and phone you used, and what happened. "It works
on a Galaxy S24 with Windows 11" is useful too. Report security problems
[privately](SECURITY.md).

## Working on the code

You need Rust 1.99+ and `protoc` (`brew install protobuf`, or `protobuf-compiler` and
`libdbus-1-dev pkg-config` on Debian and Ubuntu).

```sh
cargo run -p lanslice -- ~/some-folder   # command line
cargo run -p lanslice-gui                # desktop app
```

Before opening a pull request:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash gui/scripts/verify.sh               # macOS: renders every screen
```

`cargo deny --locked --workspace check` runs in CI too. If you change dependencies,
also run `scripts/licenses.sh`.

[AGENTS.md](AGENTS.md) has a map of the code and the **security rules that must not be
weakened**; it applies to people as well as coding agents. [SPEC.md](SPEC.md) describes
the intended behaviour, so update it when you change that. AI-assisted changes are
fine if you understand and have tested them.

The website is in `site/`: run `bash site/build.sh` and open `_site/index.html`.

Contributions are accepted under the project's licence, GPL-3.0-only.
