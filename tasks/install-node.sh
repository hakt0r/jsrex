#!/usr/bin/env sh
# Install a project node on another machine, idempotently.
#
#   jsrex task install-node node3
#   jsrex task install-node homelab homelab aarch64-unknown-linux-gnu
#
# The remote needs: SSH (passwordless sudo for setcap/linger), a user manager
# (`loginctl enable-linger`), and `~/jsrex/bin`. The binary is cross-built with
# cargo-zigbuild when the target is not the host. The project directory is
# copied with tar (no rsync), the config is created once from
# `config.example.json`, the file capability is re-applied after every binary
# swap, and the user unit is (re)started.
set -eu

target=${1:?usage: jsrex task install-node <ssh-target> [project] [target-triple]}
project=${2:-node3}
triple=${3:-}

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

if [ -z "$triple" ]; then
  machine=$(ssh "$target" uname -m)
  case "$machine" in
    aarch64) triple=aarch64-unknown-linux-gnu ;;
    x86_64) triple=x86_64-unknown-linux-gnu ;;
    *) printf 'unsupported remote arch: %s\n' "$machine" >&2; exit 1 ;;
  esac
fi

host_machine=$(uname -m)
case "$host_machine:$triple" in
  aarch64:aarch64-unknown-linux-gnu|x86_64:x86_64-unknown-linux-gnu)
    printf 'building %s natively\n' "$triple"
    cargo build --release -p rt-cli
    built=target/release/jsrex
    ;;
  *)
    printf 'cross-building %s with cargo-zigbuild\n' "$triple"
    command -v cargo-zigbuild >/dev/null || {
      printf 'install cargo-zigbuild first: cargo install --locked cargo-zigbuild\n' >&2
      exit 1
    }
    rustup target add "$triple" >/dev/null 2>&1 || true
    cargo zigbuild --release -p rt-cli --target "$triple"
    built="target/$triple/release/jsrex"
    ;;
esac

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
cp "$built" "$out/jsrex"
llvm-objcopy --only-keep-debug "$out/jsrex" "$out/jsrex.debug"
llvm-strip --strip-all "$out/jsrex"
llvm-objcopy --add-gnu-debuglink="$out/jsrex.debug" "$out/jsrex"

printf 'uploading %s\n' "$(du -h "$out/jsrex" | cut -f1)"
ssh "$target" "mkdir -p ~/jsrex/bin ~/jsrex/projects/$project ~/.config/jsrex"
scp -q "$out/jsrex" "$target:~/jsrex/bin/jsrex.new"
scp -q "$out/jsrex.debug" "$target:~/jsrex/bin/jsrex.debug.new"
tar -C "projects/$project" -cf - . | ssh "$target" "tar -C ~/jsrex/projects/$project -xf -"

ssh "$target" "set -eu
  mv ~/jsrex/bin/jsrex.new ~/jsrex/bin/jsrex
  mv ~/jsrex/bin/jsrex.debug.new ~/jsrex/bin/jsrex.debug
  chmod 755 ~/jsrex/bin/jsrex
  chmod 644 ~/jsrex/bin/jsrex.debug
  chmod +x ~/jsrex/projects/$project/dnsrex-ssh 2>/dev/null || true

  if [ ! -f ~/.config/jsrex/config.json ]; then
    cp ~/jsrex/projects/$project/config.example.json ~/.config/jsrex/config.json
    sed -i \"s#/home/anx#\$HOME#g\" ~/.config/jsrex/config.json
    chmod 600 ~/.config/jsrex/config.json
    printf 'wrote ~/.config/jsrex/config.json\n'
  fi

  sudo setcap cap_net_bind_service=+ep ~/jsrex/bin/jsrex
  sudo loginctl enable-linger \"\$USER\"

  export XDG_RUNTIME_DIR=/run/user/\$(id -u)
  ~/jsrex/bin/jsrex run ~/jsrex/projects/$project/cli.js -- install $project-node --start
  systemctl --user restart $project-node
  systemctl --user is-active $project-node
"
printf 'installed %s/%s\n' "$target" "$project"
