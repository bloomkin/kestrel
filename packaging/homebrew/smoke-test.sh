#!/bin/bash
# Test a local release archive without linking over an installed Kestrel.
set -euo pipefail

export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
tap="local/kestrel-check-$$"
name="kestrel-smoke-$$"
formula="$tap/$name"
dir="$(mktemp -d)"
export XDG_CONFIG_HOME="$dir/config"
version="$(cargo metadata --locked --format-version 1 --no-deps | jq -r '.packages[0].version')"
archive="$dir/kestrel-$version-aarch64-apple-darwin.tar.gz"
cleanup() {
  brew uninstall --force "$formula" >/dev/null 2>&1 || true
  brew untap "$tap" >/dev/null 2>&1 || true
  rm -rf "$dir"
}
trap cleanup EXIT
brew tap-new --no-git "$tap"
COPYFILE_DISABLE=1 tar -czf "$archive" -C target/release kestrel kestreld
packaging/homebrew/formula.sh "$version" "$archive" |
  sed -e "s/^class Kestrel </class KestrelSmoke$$ </" -e "s|^  url .*|  url \"file://$archive\"|" \
  > "$(brew --repository "$tap")/Formula/$name.rb"
brew install --skip-link "$formula"
prefix="$(brew --prefix "$formula")"
for name in kestrel kestreld; do
  cmp "target/release/$name" "$prefix/bin/$name"
  [[ "$("$prefix/bin/$name" --version)" == "$name $version" ]]
done
