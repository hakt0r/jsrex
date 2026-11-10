#!/bin/sh
# Opt-in soak: N connect/close/cancel cycles against a scratch listener.
# Asserts that fds and the provided-buffer ready refs return to baseline.
set -eu

cd "$(dirname "$0")/.."

cycles="${JSREX_SOAK_CYCLES:-100}"
echo "jsrex soak: ${cycles} cycles on a scratch port"

JSREX_SOAK_CYCLES="$cycles" cargo test -p rt-core --features engine \
  --test engine_smoke soak_fd_count_stable -- --ignored --nocapture
