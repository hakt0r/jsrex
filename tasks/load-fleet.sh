#!/bin/sh
# Load the whole fleet: one million-scale run spread over every app host.
# Usage: jsrex task load-fleet [total] [concurrency]
# Writes per-status counts and the wall time to $TMPDIR/jsrex-load/.
set -eu

total=${1:-100000}
par=${2:-256}
out=${TMPDIR:-/tmp}/jsrex-load
# List only hosts this node serves: one that points at another machine can cost
# up to 47s per refused connection under a parallel burst, starving the pool and
# making every protocol look slow.
hosts=${HOSTS:-"example.com www.example.com"}

mkdir -p "$out"
conf=$out/urls.conf
: > "$conf"

count=0
for host in $hosts; do
  count=$((count + 1))
done
per=$((total / (count * 3)))
for host in $hosts; do
  i=0
  while [ "$i" -lt "$per" ]; do
    printf 'url = "https://%s/"\noutput = "/dev/null"\n' "$host" >> "$conf"
    i=$((i + 1))
  done
done

run() {
  started=$(date +%s)
  curl --config "$conf" --parallel --parallel-max "$par" --max-time 10 $1 \
    -s -w '%{http_code}\n' > "$out/codes-$2.txt" || true
  ended=$(date +%s)
  echo "$2: $((ended - started))s"
}

run --http2 h2
run --http1.1 h1
run --http3 h3

for file in "$out"/codes-*.txt; do
  echo "== $file"
  sort "$file" | uniq -c | sort -rn
done
