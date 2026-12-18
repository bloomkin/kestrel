#!/bin/bash
# Refresh an existing Homebrew HEAD install directly from this working tree.
set -euo pipefail
cd "$(dirname "$0")/.."
prefix="$(brew --prefix)"
opt="$prefix/opt/kestrel"
bin="$opt/bin"
if [[ $EUID == 0 || ! -x "$bin/kestreld" || "$(cd "$opt" && pwd -P)" != "$prefix/Cellar/kestrel/HEAD-"* ]]; then
  echo "Run as your login user with Kestrel installed via Homebrew --HEAD." >&2
  exit 1
fi

cargo build --locked --release --bins --target-dir target
export PATH="$prefix/opt/node/bin:$PATH"
share="$opt/share/kestrel"
mkdir -p "$share"
stage="$(mktemp -d "$share/.stage.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/raycast"
cp -R integrations/raycast/{assets,src,package.json,package-lock.json,tsconfig.json} "$stage/raycast/"
if ! diff -qr -x node_modules -x raycast-env.d.ts -x .DS_Store "$stage/raycast" "$share/raycast" >/dev/null 2>&1 ||
   [[ ! -x "$share/raycast/node_modules/.bin/ray" ]]; then
  (
    cd "$stage/raycast"
    npm ci --include=dev --ignore-scripts --no-audit --no-fund
    node_modules/.bin/ray build -e dist -o "$stage/check" -I
  )
  if [[ -d "$share/raycast" ]]; then
    mv "$share/raycast" "$stage/previous"
  fi
  if ! mv "$stage/raycast" "$share/raycast"; then
    if [[ -d "$stage/previous" ]]; then mv "$stage/previous" "$share/raycast"; fi
    exit 1
  fi
fi

if ! cmp -s target/release/kestrel "$bin/kestrel"; then
  sudo /usr/bin/install -m 0555 target/release/kestrel "$bin/kestrel"
fi
if ! cmp -s target/release/kestreld "$bin/kestreld"; then
  sudo /usr/bin/install -m 1555 target/release/kestreld "$bin/kestreld"
  sudo /bin/launchctl kill SIGTERM system/sh.brew.kestrel
fi
"$bin/kestrel" raycast sync
"$bin/kestrel" raycast status
