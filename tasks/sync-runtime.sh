#!/usr/bin/env sh
# Thin wrapper over `jsrex deploy engine`, which reads the cloud graph for
# selection and runtime facts and the local nodes.json for SSH transport.
#
#   jsrex task sync-runtime --tag @pr --dry-run
#   jsrex task sync-runtime --tag @pr
#   jsrex task sync-runtime --all --health
#   jsrex task sync-runtime --node node1 --ref v0.2.0 --force
#
# Flags: --all, --tag, --node, --ref, --dry-run, --force, --health.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
exec "${JSREX_BIN:-$root/target/release/jsrex}" deploy engine "$@"
