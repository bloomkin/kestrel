#!/bin/bash
set -euo pipefail

version="${1:?Expected a version}"
archive="${2:?Expected a release archive}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "${archive##*/}" == "kestrel-$version-aarch64-apple-darwin.tar.gz" ]]
sha="$(shasum -a 256 "$archive" | cut -d' ' -f1)"
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$sha/g" "$(dirname "$0")/kestrel.rb.in"
