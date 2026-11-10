#!/usr/bin/env sh
# Build the artifacts a runtime release needs. Two binaries ship: `jsrex` on V8
# and `jsrex-quickjs` on QuickJS, same ops and same JS (see
# docs/benchmarks/size.md). The deployed binaries are stripped but keep a
# .gnu_debuglink, so a stack from prod still resolves to names and lines as long
# as the matching .debug file sits next to it. The binary embeds js/rt and
# vendor/, so there is no runtime tarball to ship.
#
# Usage: jsrex task release-artifacts [out-dir]
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

rev=$(git rev-parse --short HEAD)
out=${1:-/tmp/jsrex-release-$rev}
JREX_BUILD_ID=$rev
export JREX_BUILD_ID

package() {
  name=$1
  from=${2:-target/release/jsrex}
  cp "$from" "$out/$name"
  objcopy --only-keep-debug "$out/$name" "$out/$name.debug"
  strip --strip-all "$out/$name"
  objcopy --add-gnu-debuglink="$out/$name.debug" "$out/$name"
}

mkdir -p "$out"

cargo build --release -p rt-cli
package jsrex

# Both backends produce a bin named `jsrex`. Building QuickJS in the shared
# target dir overwrites the desktop binary with a runtime that has no
# navigator.gpu, and every bar started from target/release dies at once.
CARGO_TARGET_DIR=target/quickjs cargo build --release -p rt-cli --no-default-features --features quickjs
package jsrex-quickjs target/quickjs/release/jsrex

sh "$root/scripts/modules.sh" release "$out"

sha256sum "$out/jsrex" "$out/jsrex.debug" "$out/jsrex-quickjs" "$out/jsrex-quickjs.debug" > "$out/SHA256SUMS"
for module in "$out"/modules/*.so; do
  [ -f "$module" ] || continue
  sha256sum "$module" >> "$out/SHA256SUMS"
done
for debug in "$out"/modules/*.debug; do
  [ -f "$debug" ] || continue
  sha256sum "$debug" >> "$out/SHA256SUMS"
done
if [ -f "$out/modules/modules.manifest" ]; then
  sha256sum "$out/modules/modules.manifest" >> "$out/SHA256SUMS"
fi

printf '%s\n' "$out"
