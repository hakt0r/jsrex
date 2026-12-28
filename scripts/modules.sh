#!/usr/bin/env sh
# Stage `rt:` modules next to a release binary. A module is a `cdylib` built
# from an engine-free crate; this script builds each known module crate with one
# build id, copies whatever `.so` it produced into `<out>/modules`, and writes
# the line-oriented `modules.manifest` the loader reads at startup.
#
# Each module is built in its own cargo invocation. That is required: a module's
# `#[no_mangle]` table is pulled into every cdylib that links the crate, so a
# crate that both ships a module and is a dependency of another module (rt-os is
# linked by rt-systemd) must enable its table only for its own artifact.
#
# A module whose crate is not yet a `cdylib` has no `.so` and is skipped, so a
# release can ship with one module while the next is still being converted.
#
# Usage: scripts/modules.sh [debug|release] [out-dir]
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

profile=${1:-release}
case $profile in
  debug) target_dir=debug ;;
  release) target_dir=release ;;
  *)
    printf 'usage: %s [debug|release] [out-dir]\n' "$0" >&2
    exit 2
    ;;
esac

triple=${JSREX_MODULE_TARGET:-}
glibc=${JSREX_MODULE_GLIBC:-}
# A `dev` binary stamps itself `dev` (build.rs), so its modules must too: the
# loader skips a module staged for another build id. Only a release build takes
# the commit id, which is what a deploy ships.
if [ -n "${JREX_BUILD_ID:-}" ]; then
  build_id=$JREX_BUILD_ID
elif [ "$profile" = debug ]; then
  build_id=dev
else
  build_id=$(git rev-parse --short HEAD 2>/dev/null || printf dev)
fi
JREX_BUILD_ID=$build_id
export JREX_BUILD_ID

out=${2:-/tmp/jsrex-modules-$build_id}
dir=$out/modules

if [ -z "${OBJCOPY:-}" ]; then
  if command -v llvm-objcopy >/dev/null 2>&1; then OBJCOPY=llvm-objcopy; else OBJCOPY=objcopy; fi
fi
if [ -z "${STRIP:-}" ]; then
  if command -v llvm-strip >/dev/null 2>&1; then STRIP=llvm-strip; else STRIP=strip; fi
fi

# crate specifier [features] — one line per module, artifact is `lib<crate with _>.so`.
modules='rt-plugin-demo rt:demo
rt-systemd rt:systemd
rt-secrets rt:secrets
rt-ffi rt:ffi
rt-ui rt:ui plugin
rt-ui-webview rt:ui/webview
rt-gpui rt:gpui
rt-dev rt:dev
rt-gpu rt:gpu
rt-gfx rt:gfx
rt-audio rt:audio
rt-web rt:web
rt-tokenize rt:tokenize
rt-auth rt:auth
rt-fcgi rt:fcgi
rt-os rt:desktop desktop,plugin'

# A virtual package has no `.so` of its own: it names the modules that together
# provide it. It is written to the manifest only when every member is present,
# so `jsrex add rt:http` never promises a half-installed package.
packages='rt:http rt:http/client rt:http/server
rt:net rt:net/client rt:net/server'

host=$(rustc -vV | sed -n 's/^host: //p')
cross=
[ -n "$triple" ] && [ "$triple" != "$host" ] && cross=1

# zigbuild links with its own sysroot, which does not carry the host's GTK/
# glib stack. On a native target those libraries are ABI-correct, so point the
# linker at the multiarch libdir the build host's pkg-config reports.
if [ -n "$triple" ] && [ -z "$cross" ]; then
  native_libdir=$(pkg-config --variable=libdir gtk+-3.0 2>/dev/null || true)
  [ -n "$native_libdir" ] && RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-L$native_libdir"
  export RUSTFLAGS
fi

if [ -n "$triple" ]; then
  target_arg=$triple
  [ -n "$glibc" ] && target_arg=$triple.$glibc
  artifact_dir=${CARGO_TARGET_DIR:-target}/$triple/$target_dir
else
  target_arg=
  artifact_dir=${CARGO_TARGET_DIR:-target}/$target_dir
fi

build_one() {
  crate=$1
  features=$2
  extra=$3
  args="-p $crate"
  if [ -n "$features" ]; then args="$args --features $features"; fi
  if [ -n "$extra" ]; then args="$args $extra"; fi
  if [ -n "$triple" ]; then
    if [ "$profile" = release ]; then
      cargo zigbuild --release --target "$target_arg" $args
    else
      cargo zigbuild --target "$target_arg" $args
    fi
  else
    if [ "$profile" = release ]; then
      cargo build --release $args
    else
      cargo build $args
    fi
  fi
}

mkdir -p "$dir"
entries=$dir/.entries
: > "$entries"

while read -r crate specifier features; do
  [ -z "$crate" ] && continue
  # GPUI's windowing stack (blade, cosmic-text, fontconfig, xkbcommon) is a
  # desktop-only capability; cross-building it is not meaningful.
  [ -n "$cross" ] && [ "$crate" = rt-gpui ] && continue
  [ -n "$cross" ] && [ "$crate" = rt-ui-webview ] && continue
  extra=
  [ -n "$cross" ] && [ "$crate" = rt-audio ] && extra=--no-default-features
  build_one "$crate" "$features" "$extra"
  lib=lib$(printf '%s' "$crate" | tr '-' '_').so
  artifact=$artifact_dir/$lib
  [ -f "$artifact" ] || continue
  cp "$artifact" "$dir/$lib"
  "$OBJCOPY" --only-keep-debug "$dir/$lib" "$dir/$lib.debug"
  "$STRIP" --strip-all "$dir/$lib"
  "$OBJCOPY" --add-gnu-debuglink="$dir/$lib.debug" "$dir/$lib"
  hash=$(sha256sum "$dir/$lib")
  printf '%s %s %s\n' "$specifier" "$lib" "${hash%% *}" >> "$entries"
done <<EOF
$modules
EOF

printf '%s\n' "$packages" | while read -r name members; do
  present=yes
  for member in $members; do
    grep -q "^$member " "$entries" || present=no
  done
  if [ "$present" = yes ]; then printf 'package %s %s\n' "$name" "$members"; fi
done > "$dir/.packages"

{
  printf '# jsrex modules v1\n'
  printf 'build %s\n' "$build_id"
  cat "$dir/.packages"
  sort "$entries"
} > "$dir/modules.manifest"
rm -f "$entries" "$dir/.packages"

printf '%s\n' "$dir"
