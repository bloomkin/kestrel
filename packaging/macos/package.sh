#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."

profile="${1:-release}"
if [[ $# -gt 1 || ( "$profile" != debug && "$profile" != release && "$profile" != distribution ) ]]; then
    echo "Usage: $0 [debug|release|distribution]" >&2
    exit 2
fi

if [[ "$(uname -s):$(uname -m)" != "Darwin:arm64" ]]; then
    echo "Packaging requires an Apple Silicon Mac." >&2
    exit 1
fi

output="$PWD/target/macos"
version="$(cargo pkgid --locked | sed 's/.*[#@]//')"
app="$output/Kestrel.app"
dmg="$output/Kestrel-$version-arm64.dmg"
sparkle_version=2.10.1
sparkle_sha256=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27
sparkle_dir="$output/sparkle-$sparkle_version"
sign_identity=${MACOS_SIGN_IDENTITY:--}

sign_flags=(--force --sign "$sign_identity")
app_flags=("${sign_flags[@]}")
if [[ "$sign_identity" != "-" ]]; then
    sign_flags+=(--timestamp)
    # Ad hoc signatures have no team ID for the hardened runtime's library validation.
    app_flags=("${sign_flags[@]}" --options runtime)
fi
sign_app() {
    if [[ "$sign_identity" != "-" ]]; then
        tunnel_id="io.github.timwedde.kestrel.tunnel"
        tunnel="$app/Contents/Library/SystemExtensions/$tunnel_id.systemextension"
        mkdir -p "$tunnel/Contents/MacOS"
        xcrun swiftc -swift-version 5 -target arm64-apple-macosx12.0 -O \
            packaging/macos/tunnel/{Provider,main}.swift -o "$tunnel/Contents/MacOS/$tunnel_id"
        uv run packaging/macos/tunnel/provision.py "$app" "$tunnel"
        codesign "${app_flags[@]}" --entitlements "$output/tunnel.entitlements" "$tunnel"
        app_flags+=(--entitlements "$output/host.entitlements")
    fi
    codesign "${app_flags[@]}" "$app"
    codesign --verify --deep --strict "$app"
}

if [[ "$profile" == debug ]]; then
    : "${MACOS_SIGN_IDENTITY:?Set a Developer ID signing identity}"
    : "${MACOS_APP_PROFILE:?Set the host Developer ID provisioning profile path}"
    : "${MACOS_TUNNEL_PROFILE:?Set the extension Developer ID provisioning profile path}"
    [[ "$sign_identity" != "-" ]] || { echo "Debug routing requires a Developer ID signature" >&2; exit 1; }
    output="$PWD/target/macos-debug"
    app="$output/Kestrel.app"
    MACOSX_DEPLOYMENT_TARGET=12.0 CARGO_TARGET_DIR="$PWD/target" cargo build --locked --features system-tunnel
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS"
    install -m 755 target/debug/kestrel "$app/Contents/MacOS/kestrel"
    cp packaging/macos/Info.plist "$app/Contents/Info.plist"
    # macOS compares bundle versions before replacing an installed extension.
    plutil -insert CFBundleVersion -string "$(git rev-list --count HEAD)" "$app/Contents/Info.plist"
    plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
    sign_app
    printf 'Built %s\n' "$app"
    exit 0
fi

if [[ -n "${SPARKLE_FEED_URL:-}" || -n "${SPARKLE_PUBLIC_KEY:-}" ]]; then
    : "${SPARKLE_FEED_URL:?Set the Sparkle appcast URL}"
    : "${SPARKLE_PUBLIC_KEY:?Set the Sparkle public key}"
fi
build_args=(--locked --profile "$profile")
if [[ "$sign_identity" != "-" ]]; then
    build_args+=(--features system-tunnel)
    : "${MACOS_APP_PROFILE:?Set the host Developer ID provisioning profile path}"
    : "${MACOS_TUNNEL_PROFILE:?Set the extension Developer ID provisioning profile path}"
    : "${SPARKLE_FEED_URL:?Release bundles require an appcast URL}"
    : "${SPARKLE_PUBLIC_KEY:?Release bundles require the Sparkle public key}"
fi

mkdir -p "$sparkle_dir"
archive="$sparkle_dir/Sparkle-$sparkle_version.tar.xz"
if [[ ! -f "$archive" ]]; then
    curl --fail --location --silent --show-error --retry 3 \
        "https://github.com/sparkle-project/Sparkle/releases/download/$sparkle_version/Sparkle-$sparkle_version.tar.xz" \
        --output "$archive.partial"
    mv "$archive.partial" "$archive"
fi
printf '%s  %s\n' "$sparkle_sha256" "$archive" | shasum -a 256 --check
# Keep the verified archive, but never mix files from different extractions.
sparkle_dir="$sparkle_dir/extracted"
rm -rf "$sparkle_dir"
mkdir "$sparkle_dir"
tar -xf "$archive" -C "$sparkle_dir"

MACOSX_DEPLOYMENT_TARGET=12.0 CARGO_TARGET_DIR="$PWD/target" cargo build "${build_args[@]}"

rm -rf "$app"
mkdir -p "$app/Contents/"{MacOS,Resources,Frameworks}
install -m 755 "target/$profile/kestrel" "$app/Contents/MacOS/kestrel"
cp "$sparkle_dir/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE.txt"
packaging/macos/dependency-notices.sh "$output" "$app/Contents/Resources"
plist="$app/Contents/Info.plist"
cp packaging/macos/Info.plist "$plist"
icons="$output/Kestrel-icons.plist"
xcrun actool --compile "$app/Contents/Resources" --platform macosx --target-device mac \
    --minimum-deployment-target 12.0 --app-icon Kestrel \
    --output-partial-info-plist "$icons" assets/icons/Kestrel.icon
/usr/libexec/PlistBuddy -c "Merge '$icons'" "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
if [[ -n "${SPARKLE_FEED_URL:-}" ]]; then
    plutil -insert SUFeedURL -string "$SPARKLE_FEED_URL" "$plist"
    plutil -insert SUPublicEDKey -string "$SPARKLE_PUBLIC_KEY" "$plist"
fi

framework="$app/Contents/Frameworks/Sparkle.framework"
ditto "$sparkle_dir/Sparkle.framework" "$framework"
sparkle="$framework/Versions/Current"
# Kestrel is not sandboxed and uses Sparkle's default in-process services.
rm -rf "$framework/XPCServices" "$sparkle/XPCServices"

for component in "$sparkle/Autoupdate" "$sparkle/Updater.app" "$framework"; do
    codesign "${app_flags[@]}" "$component"
done
sign_app

background_2x="$PWD/packaging/macos/background@2x.png"
sips -z 320 560 "$background_2x" --out "$output/background.png"
tiffutil -cathidpicheck "$output/background.png" "$background_2x" -out "$output/background.tiff"

rm -f "$dmg"
uvx --from dmgbuild==2.0.0 dmgbuild -s packaging/macos/dmg.py \
    -D "app=$app" -D "background=$output/background.tiff" "Kestrel" "$dmg"

if [[ "$sign_identity" != "-" ]]; then
    codesign "${sign_flags[@]}" "$dmg"
    codesign --verify --strict "$dmg"
fi
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'dmg=%s\nsparkle_bin=%s\n' "$dmg" "$sparkle_dir/bin" >> "$GITHUB_OUTPUT"
fi
printf 'Built %s\n' "$dmg"
