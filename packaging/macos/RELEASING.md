# Kestrel for macOS

Kestrel targets Apple silicon and macOS 12 or later. Building the installer requires Rust with rustup, Xcode 26 or newer selected with `xcode-select`, and [uv](https://docs.astral.sh/uv/).

## Build locally

```sh
xcrun metal --version || xcodebuild -downloadComponent MetalToolchain
rustup component add rust-docs
cargo test --locked
packaging/macos/package.sh
```

The script creates an ad hoc signed `target/macos/Kestrel.app` and `target/macos/Kestrel-<version>-arm64.dmg`. Pass `distribution` to use the release workflow's fat LTO profile. Local builds omit update checks unless both `SPARKLE_FEED_URL` and `SPARKLE_PUBLIC_KEY` are set.

## Configure GitHub Actions

The repository must be public before pushing a release tag. Installed copies must be able to download the appcast, DMG, and any delta without signing in. The workflow uses this repository’s GitHub Releases and embeds the feed URL ending in `/releases/latest/download/appcast.xml`.

Under **Settings → Secrets and variables → Actions**, configure these values.

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `MACOS_CERTIFICATE_P12_BASE64` | Base64 of a password-protected Developer ID Application certificate and private key export (`.p12`) |
| Secret | `MACOS_CERTIFICATE_PASSWORD` | Password for the export |
| Secret | `APPLE_NOTARY_KEY_BASE64` | Base64 of an App Store Connect team API private key (`.p8`) |
| Secret | `APPLE_NOTARY_KEY_ID` | App Store Connect key ID |
| Secret | `APPLE_NOTARY_ISSUER_ID` | App Store Connect issuer ID |
| Secret | `SPARKLE_PRIVATE_KEY` | Contents of the private key file exported by Sparkle |
| Variable | `SPARKLE_PUBLIC_KEY` | Matching Sparkle Ed25519 public key |

Encode the Apple files with `base64 -i FILE`. For a new signing key, run `bin/generate_keys --account Kestrel` from the [Sparkle distribution](https://github.com/sparkle-project/Sparkle/releases). Add `-p` to print the public key or `-x FILE` to export the private key outside the repository. Keep a secure backup for future updates.

## Publish a release

Commit the new version in `Cargo.toml` and `Cargo.lock`. Push the commit and a matching stable tag to GitHub. For example, for version 0.1.1 run the following.

```sh
git tag v0.1.1
git push origin HEAD
git push origin v0.1.1
```

The tag starts the macOS workflow. It signs the app and DMG with Developer ID, notarizes and staples the DMG, and signs the Sparkle appcast. When Sparkle produces a delta from the previous stable DMG, the workflow applies it and checks the patched app’s signature before publishing all assets together. The full DMG remains available for every update.
