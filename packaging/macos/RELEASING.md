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

Ad hoc builds and ordinary `cargo run` builds omit the system tunnel. To compile and test the host bridge without installing anything, use `cargo test --locked --features system-tunnel`.

## Provision the system tunnel

Register both explicit macOS identifiers with the same Apple Developer team. Enable [Network Extensions](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.networking.networkextension) for both, and System Extension installation for the host. Create a Developer ID provisioning profile for each using the release certificate.

| Bundle | Identifier | Local profile path variable |
| --- | --- | --- |
| Host | `io.github.timwedde.kestrel` | `MACOS_APP_PROFILE` |
| Packet tunnel | `io.github.timwedde.kestrel.tunnel` | `MACOS_TUNNEL_PROFILE` |

For a local tunnel test, export both profile paths and `MACOS_SIGN_IDENTITY` (Developer ID Application). Run `packaging/macos/package.sh debug` to build `target/macos-debug/Kestrel.app` without Sparkle or a disk image. The script does not install or launch the app.

Before installing a debug build, [notarize the signed app](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution). macOS can reject an unnotarized tunnel during activation even when both signatures pass `codesign --verify`. Use a saved `notarytool` Keychain profile for your team. The submit command uploads the compiled app and extension to Apple.

```sh
app=target/macos-debug/Kestrel.app
ditto -c -k --keepParent "$app" target/macos-debug/Kestrel.zip
xcrun notarytool submit target/macos-debug/Kestrel.zip --keychain-profile "$NOTARY_PROFILE" --wait
```

Once Apple reports `Accepted`, staple the ticket to that same build and check both components before copying it to Applications.

```sh
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=2 "$app"
codesign --verify --strict -R="notarized" "$app"/Contents/Library/SystemExtensions/*.systemextension
```

For a signed release build, also export `SPARKLE_FEED_URL` and `SPARKLE_PUBLIC_KEY` before running the package script. The script checks both profiles for `packet-tunnel-provider-systemextension` and signs the embedded extension before the app. It uses a team-prefixed macOS app group for the extension’s [Mach service](https://developer.apple.com/forums/thread/776759).

Install the signed app in Applications. Choose **Start VPN** with a connected tailnet and at least one peer. On first connection, approve Kestrel’s network extension in System Settings and allow the VPN configuration when prompted. macOS may require a restart after an extension update.

## Configure GitHub Actions

The repository must be public before pushing a release tag. Installed copies must be able to download the appcast, DMG, and any delta without signing in. The workflow uses this repository’s GitHub Releases and embeds the feed URL ending in `/releases/latest/download/appcast.xml`.

Under **Settings → Secrets and variables → Actions**, configure these values.

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `MACOS_CERTIFICATE_P12_BASE64` | Base64 of a password-protected Developer ID Application certificate and private key export (`.p12`) |
| Secret | `MACOS_APP_PROFILE_BASE64` | Base64 of the host Developer ID provisioning profile |
| Secret | `MACOS_TUNNEL_PROFILE_BASE64` | Base64 of the packet tunnel Developer ID provisioning profile |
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
