# Homebrew releases

The [public tap](https://github.com/timwedde/homebrew-tap) contains the installable formula. The source template and release automation live here. The stable package targets Apple silicon on macOS 13 or later. To build the latest development commit, use `brew install --HEAD timwedde/tap/kestrel`.

## Release a version

1. Bump the package version in `Cargo.toml` and `Cargo.lock`.
2. Review the [changelog](../../CHANGELOG.md). Move the unreleased bullets under a dated heading such as `## 0.2.0 — 2026-12-22` and leave an empty `## Unreleased` above it.
3. Preview the GitHub release notes with `awk -v version=0.2.0 -f packaging/release-notes.awk CHANGELOG.md` from the repository root, substituting the new version. The workflow requires exactly one dated section with at least one bullet for that version.
4. Commit all three files, tag the commit `vX.Y.Z`, and push the commit and tag to origin.

GitHub Actions runs tests, signs both executables with Developer ID, submits them to Apple for notarization and publishes a tarball and SHA-256 checksum to the Kestrel GitHub Release. The Homebrew job checks the anonymous downloads before updating the formula on the tap’s main branch.

If publication succeeds but the tap update fails, rerun the failed job. It uses the published archive and skips downgrades. The first successful tagged release adds the stable package to the tap.

## Credentials

The Kestrel repository uses these GitHub Actions secrets.

- `MACOS_CERTIFICATE_P12_BASE64` and `MACOS_CERTIFICATE_PASSWORD` for signing.
- `APPLE_NOTARY_KEY_BASE64`, `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID` for notarization.
- `HOMEBREW_TAP_DEPLOY_KEY` for the write-enabled SSH deploy key registered only on `timwedde/homebrew-tap`.

## Local development

On a Mac with a Homebrew `--HEAD` install, Node.js and the boot service already running, use `./scripts/install-dev.sh` to install the working tree directly, including uncommitted changes. This leaves the Homebrew receipt unchanged. It requests sudo for changed executables and restarts the daemon only when its binary changes, briefly interrupting connections. If you enabled Raycast with `kestrel raycast install`, the script also syncs the extension.

## Local verification

Run `cargo build --locked --release --bins`, then `packaging/homebrew/smoke-test.sh`. This installs a temporary, unlinked copy, checks both binaries and removes the temporary formula. It does not start the daemon.

## Raycast

With Raycast running, use `kestrel raycast install` once per macOS account without sudo. This registers a local development extension and installs a user LaunchAgent. The formula installs Node.js and the locked npm dependencies in the Homebrew keg. The CLI stages writable sources in `~/Library/Application Support/Kestrel/Raycast`.

The agent checks at login, when Homebrew changes its `opt` directory and every five minutes to catch missed updates. It exits immediately when the installed build is current or Raycast is closed. Use `kestrel raycast status` to check the last successful build or `kestrel raycast update` to retry immediately. If you removed the extension from Raycast, run `kestrel raycast install` again to register it.

Before uninstalling Kestrel, run `kestrel raycast uninstall` in each account that enabled it. This removes the agent and staged sources. Remove Kestrel under Raycast Settings → Extensions to delete the registration.

For extension development, stop managed updates first. Run `cd integrations/raycast && npm ci && npm run dev` in the checkout. Press Control-C to stop watching.

## Update

Stop the service before upgrading and start it again afterward. This briefly interrupts connectivity, so use a separate access path on remote machines.

```sh
sudo brew services stop timwedde/tap/kestrel
brew update
brew upgrade timwedde/tap/kestrel
sudo brew services start timwedde/tap/kestrel
```

For Macs that still use the old `timwedde/kestrel` source tap, Homebrew requires uninstalling the old formula before installing from `timwedde/tap`. Schedule this change with local access. Uninstalling the formula leaves the daemon’s machine identities in `/Library/Application Support/Kestrel`.
