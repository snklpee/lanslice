# Releasing

The repository owner releases. Version rules are in [AGENTS.md](../AGENTS.md#versioning).

1. On a branch, change the version everywhere AGENTS.md lists (`scripts/version.sh
   --check` compares them) and add a `CHANGELOG.md` section. If dependencies
   changed, run `scripts/licenses.sh`.
2. Merge the checked PR to `main`. CI runs automatically on pull requests only.
   Before tagging, run `gh workflow run ci.yml --ref main` and wait for **CI gate**
   to pass on the exact commit you will tag. If `main` moves, tag the verified
   commit or run CI on the new one.
3. Tag that commit and push the tag:

   ```sh
   git tag -a v0.2.0-alpha.9 -m "Lanslice 0.2.0-alpha.9"
   git push origin v0.2.0-alpha.9
   ```

   The Release workflow checks the tag, builds every target without a cache, and
   creates a **draft** with checksums and build attestations.
4. Download the DMG from the draft, install it, and try a transfer.
5. Publish the draft. This also updates the website's download links.

   ```sh
   gh release edit v0.2.0-alpha.9 --draft=false
   ```

`v*` tags cannot be moved or deleted. If a draft is bad, delete the draft, fix the
problem and release the next number. If a published release is bad, say so in its
notes and release a higher version; never replace its files.

If GitHub Actions is down, `gui/scripts/package-macos.sh` builds the DMG locally,
without an attestation.

## What is tested

| Target | Automatic | By hand |
| --- | --- | --- |
| macOS, Apple silicon | CLI and app tests, UI snapshots, package | Install, update, Android transfers |
| macOS, Intel | Package built, CLI started | Nothing |
| Windows, Linux (x86-64) | CLI tests, app built, CLI started | Nothing |

## Notarization

Not done yet. Until then macOS blocks the first launch of a download, and treats
every build as a new app when it comes to permissions. Notarization fixes both.

What it needs:

1. An [Apple Developer Program](https://developer.apple.com/programs/) membership,
   99 USD a year. Apple waives the fee only for some organizations, not
   individuals. An individual's certificate shows their **legal name** to anyone who
   inspects the app; an organization's shows the organization.
2. A **Developer ID Application** certificate and an App Store Connect API key for
   `notarytool`.

The scripts are ready for them, but untested without a certificate:

```sh
export LANSLICE_SIGN_IDENTITY="Developer ID Application: … (TEAMID)"
export LANSLICE_NOTARY_KEY=/path/AuthKey_XXXX.p8
export LANSLICE_NOTARY_KEY_ID=XXXX LANSLICE_NOTARY_ISSUER=…
bash gui/scripts/package-macos.sh
```

That signs with the hardened runtime, notarizes and staples the app and then the
DMG. Test the first one thoroughly: the hardened runtime can block things ad-hoc
builds allow. Then add a signing job to the Release workflow, in an environment
that only `v*` tags can use, so pull requests can never reach the key.

The Homebrew cask repository also expects notarized apps, so that comes after.
