#!/bin/bash
set -euo pipefail

version="$(cargo metadata --locked --format-version 1 --no-deps | jq -r '.packages[0].version')"
if [[ ! "$GITHUB_REF_NAME" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ || "$GITHUB_REF_NAME" != "v$version" ]]; then
    echo "Expected a release tag matching Cargo.toml (v$version)." >&2
    exit 1
fi

: "${MACOS_CERTIFICATE_P12_BASE64:?Set the Developer ID certificate secret}"
: "${MACOS_CERTIFICATE_PASSWORD:?Set the certificate export password secret}"
umask 077
signing_dir="$(mktemp -d "$RUNNER_TEMP/kestrel-signing.XXXXXX")"
keychain="$signing_dir/release.keychain-db"
trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -rf "$signing_dir"' EXIT
password="$(openssl rand -hex 24)"
printf '%s' "$MACOS_CERTIFICATE_P12_BASE64" | base64 --decode > "$signing_dir/certificate.p12"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$signing_dir/certificate.p12" -k "$keychain" \
  -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain"
security list-keychains -d user -s "$keychain"
MACOS_SIGN_IDENTITY="$(security find-identity -v -p codesigning "$keychain" |
  awk '/Developer ID Application:/ { print $2 }')"
if [[ ! "$MACOS_SIGN_IDENTITY" =~ ^[0-9A-Fa-f]{40}$ ]]; then
  echo "Expected one valid Developer ID Application identity." >&2
  exit 1
fi

unset MACOS_CERTIFICATE_PASSWORD MACOS_CERTIFICATE_P12_BASE64
mkdir "$signing_dir/bin"
for name in kestrel kestreld; do
    binary="$signing_dir/bin/$name"
    install -m 755 "target/release/$name" "$binary"
    codesign --force --timestamp --options runtime --sign "$MACOS_SIGN_IDENTITY" "$binary"
    codesign --verify --strict "$binary"
    [[ "$("$binary" --version)" == "$name $version" ]]
done

# Apple accepts a ZIP submission. Distribute the same signed files as a tarball.
ditto -c -k "$signing_dir/bin" "$signing_dir/kestrel.zip"
: "${APPLE_NOTARY_KEY_BASE64:?Set the notarization API key secret}"
: "${APPLE_NOTARY_KEY_ID:?Set the notarization key ID secret}"
: "${APPLE_NOTARY_ISSUER_ID:?Set the notarization issuer ID secret}"
key="$signing_dir/AuthKey_${APPLE_NOTARY_KEY_ID}.p8"
printf '%s' "$APPLE_NOTARY_KEY_BASE64" | base64 --decode > "$key"
auth=(--key "$key" --key-id "$APPLE_NOTARY_KEY_ID" --issuer "$APPLE_NOTARY_ISSUER_ID")
result="$(xcrun notarytool submit "$signing_dir/kestrel.zip" "${auth[@]}" --wait --timeout 30m --output-format json)"
printf '%s\n' "$result"
if [[ "$(jq -r .status <<< "$result")" != "Accepted" ]]; then
  id="$(jq -er .id <<< "$result")"
  xcrun notarytool log "$id" "${auth[@]}"
  exit 1
fi

mkdir -p dist
archive="kestrel-$version-aarch64-apple-darwin.tar.gz"
COPYFILE_DISABLE=1 tar -czf "dist/$archive" -C "$signing_dir/bin" kestrel kestreld
(cd dist && shasum -a 256 "$archive" > checksums.txt)
