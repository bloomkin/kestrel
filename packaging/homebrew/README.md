# Homebrew releases

The [public tap](https://github.com/timwedde/homebrew-tap) contains the installable formula. The source template and release automation live here. The stable package targets Apple silicon on macOS 13 or later. To build the latest development commit, use `brew install --HEAD timwedde/tap/kestrel`.

## Release a version

1. Bump the package version in Cargo.toml and Cargo.lock and commit both.
2. Tag that commit `vX.Y.Z` and push the commit and tag to origin.
3. GitHub Actions runs tests, signs both executables with Developer ID, submits them to Apple for notarization and publishes a tarball and SHA-256 checksum to the Kestrel GitHub Release. The Homebrew job checks the anonymous downloads before updating the formula on the tap’s main branch.

If publication succeeds but the tap update fails, rerun the failed job. It uses the published archive and skips downgrades. The first successful tagged release adds the stable package to the tap.

## Credentials

The Kestrel repository uses these GitHub Actions secrets.

- `MACOS_CERTIFICATE_P12_BASE64` and `MACOS_CERTIFICATE_PASSWORD` for signing.
- `APPLE_NOTARY_KEY_BASE64`, `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID` for notarization.
- `HOMEBREW_TAP_DEPLOY_KEY` for the write-enabled SSH deploy key registered only on `timwedde/homebrew-tap`.

## Local verification

Run `cargo build --locked --release --bins`, then `packaging/homebrew/smoke-test.sh`. This installs a temporary, unlinked copy, checks both binaries and removes the temporary formula. It does not start the daemon.

## Update

Stop the service before upgrading and start it again afterward. This briefly interrupts connectivity, so use a separate access path on remote machines.

```sh
sudo brew services stop timwedde/tap/kestrel
brew update
brew upgrade timwedde/tap/kestrel
sudo brew services start timwedde/tap/kestrel
```

For Macs that still use the old `timwedde/kestrel` source tap, Homebrew requires uninstalling the old formula before installing from `timwedde/tap`. Schedule this change with local access. Uninstalling the formula leaves the daemon’s machine identities in `/Library/Application Support/Kestrel`.
