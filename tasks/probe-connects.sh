#!/bin/sh
# Report curl's connect count and per-transfer time for a protocol, so a
# missing connection reuse or one stalling host shows up immediately.
# Usage: [HOSTS="a b c"] jsrex task probe-connects <http2|http3> [per-host] [parallel]
set -u
proto=$1
per=${2:-5}
par=${3:-64}
hosts=${HOSTS:-"hazel.example www.hazel.example cv.hazel.example lemon.example compl-ai.hazel.example auth.hazel.example apricot.example infra.example indigo.example koala.example"}
out=/tmp/jsrex-probe
mkdir -p "$out"
conf=$out/$proto.conf
: > "$conf"
for host in $hosts; do
  i=0
  while [ "$i" -lt "$per" ]; do
    printf 'url = "https://%s/"\noutput = "/dev/null"\n' "$host" >> "$conf"
    i=$((i + 1))
  done
done
started=$(date +%s%N)
curl --config "$conf" --parallel --parallel-max "$par" "--$proto" -s \
  -w '%{url_effective} %{num_connects} %{time_total} %{http_version} %{http_code}\n' > "$out/$proto.txt"
ended=$(date +%s%N)
ms=$(((ended - started) / 1000000))
awk -v ms="$ms" '{c[$2]++; t+=$3; n++; if ($3 > 0.5) slow[$1]++; if ($3 > max) max = $3}
  END {printf "requests=%d new_connects=%d wall=%dms mean=%.3fs max=%.3fs\n", n, c[1]+0, ms, t/n, max; for (u in slow) printf "  slow %dx %s\n", slow[u], u}' "$out/$proto.txt"
