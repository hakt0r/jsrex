#!/bin/sh
# Parallel workspace test run: see scripts/test.py for the scheduler.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
exec python3 "$root/scripts/test.py" "$@"
