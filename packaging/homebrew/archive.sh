#!/bin/bash
set -euo pipefail

bin_dir="${1:?Expected a directory containing the binaries}"
archive="${2:?Expected a release archive path}"
COPYFILE_DISABLE=1 tar -czf "$archive" -C "$bin_dir" kestrel kestreld \
  -C "$PWD" integrations/raycast/{assets,src,package.json,package-lock.json,tsconfig.json}
