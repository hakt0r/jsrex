#!/usr/bin/env sh
# Run the real-process cell matrix and print the table.
#
#   jsrex task matrix
#
# Scenarios bind loopback ports, so the test harness runs with one thread.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

exec cargo test -p rt-cli --test matrix -- --nocapture --test-threads=1
