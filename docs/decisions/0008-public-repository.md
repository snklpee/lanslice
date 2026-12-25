# 0008: Public repository, CI and releases

Date: 2026-12-26. Requested by the user, who is the only maintainer.

- **History rewritten before publishing.** Every commit is authored by `snklpee` with
  GitHub's noreply address. The original stays in a private local backup.
- **One required check, "CI gate",** and no required reviewer, since nobody else
  could approve. The owner can bypass it.
- **Tag, draft, try, publish.** The workflow never publishes by itself, because CI
  cannot test a transfer with a phone.
- **Attestations instead of signatures** until notarization is possible.
- **Release notes come from `CHANGELOG.md`,** so they are written for users.
- **`rqs_lib` and Rune are updated by hand,** not by Dependabot: both are pinned to
  reviewed commits and touch the security rules in AGENTS.md.
- **The website is plain HTML in `site/`** without scripts or outside requests, like
  the product. `site/build.sh` fills in the newest release.
- **The minimum Rust version is 1.89 for the CLI and 1.99 for the desktop app.** 1.85
  was stated before, but the locked dependencies do not build with it.
