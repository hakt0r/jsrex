#!/bin/sh
# A/B one host: same client, same concurrency, HTTP/2 against HTTP/1.1.
# Usage: jsrex task ab-protocol [count] [concurrency] [host]
set -eu
count=${1:-4000}
par=${2:-256}
host=${3:-hazel.example}
out=${TMPDIR:-/tmp}/jsrex-ab
mkdir -p "$out"

conf=$out/urls.conf
: > "$conf"
i=0
while [ "$i" -lt "$count" ]; do
  printf 'url = "https://%s/"\noutput = "/dev/null"\n' "$host" >> "$conf"
  i=$((i + 1))
done

go() {
  started=$(date +%s%N)
  curl --config "$conf" --parallel --parallel-max "$par" "$1" -s -w '%{http_code}\n' > "$out/$2.txt" || true
  ended=$(date +%s%N)
  ms=$(((ended - started) / 1000000))
  ok=$(grep -c '^200$' "$out/$2.txt" || true)
  printf '%s: %s ok of %s in %sms (%s req/s)\n' "$2" "$ok" "$count" "$ms" "$((count * 1000 / ms))"
}

go --http2 h2
go --http1.1 h1
go --http3 h3
