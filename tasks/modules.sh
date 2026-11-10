#!/usr/bin/env sh
# Stage the dev module tree next to the debug binary. `jsrex test` and the
# engine-feature `cargo test` runs load real `.so`s, not compiled-in ops, so the
# crate must be built and staged with the same build id as the binary first.
# The build id defaults to `dev`, matching rt-core's fallback.
#
# Usage: jsrex task modules
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

build_id=${JREX_BUILD_ID:-dev}
JREX_BUILD_ID=$build_id
export JREX_BUILD_ID

if [ ! -d target/debug ]; then
  printf 'target/debug is missing; build the debug binary first:\n' >&2
  printf '  cargo build -p rt-cli\n' >&2
  printf 'then re-run: jsrex task modules\n' >&2
  exit 1
fi

sh "$root/scripts/modules.sh" debug target/debug
