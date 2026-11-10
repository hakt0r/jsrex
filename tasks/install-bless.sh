#!/usr/bin/env sh
# Install the one privileged helper that `jsrex dev bless` uses.
#
# Run this as your user, NOT with sudo. It builds the helper as you, then asks
# sudo only for the install. After this, rebuilding the release binary and
# re-applying cap_net_bind_service needs no sudo:
#
#   jsrex task install-bless
#   jsrex dev bless --bin target/release/jsrex
#
# The helper can only set/remove cap_net_bind_service on a regular file named
# `jsrex`, owned by the caller and not group/world-writable.
set -eu

if [ "$(id -u)" -eq 0 ]; then
  printf 'run as your user, not with sudo; the script asks for sudo only to install\n' >&2
  exit 1
fi

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

cargo build --release -p rt-bless

sudo install -d -o root -g root -m 755 /usr/local/libexec
sudo chown root:root /usr/local/libexec
sudo chmod 755 /usr/local/libexec
sudo install -o root -g root -m 4755 target/release/rt-bless /usr/local/libexec/jsrex-bless

printf 'installed %s\n' /usr/local/libexec/jsrex-bless
/usr/sbin/getcap /usr/local/libexec/jsrex-bless 2>/dev/null || true
