#!/usr/bin/env bash
# Standard-client (curl) load loop for the HTTP/2 and HTTP/3 server benchmark.
# The in-house jsrex h2 client currently carries one request per connection and
# wedges after repeated connection churn, so curl is the fallback that exercises
# the server honestly: it multiplexes parallel transfers over one h2/h3
# connection and reports the protocol version it actually negotiated.
#
# Called by protocol.sh (CLIENT=curl); every value comes from BENCH_* env vars.
set -uo pipefail
export LC_ALL=C

mode=${BENCH_MODE:-h2c}
host=${BENCH_HOST:-127.0.0.1}
port=${BENCH_PORT:-18081}
path=${BENCH_PATH:-/}
conns=${BENCH_CONNS:-64}
batch=${BENCH_BATCH:-$((conns * 16))}
dur=${BENCH_DUR_MS:-2000}
cert=${BENCH_CERT:-}
server_name=${BENCH_SERVER_NAME:-localhost}
timeout_ms=${BENCH_REQUEST_TIMEOUT_MS:-10000}
max_time=$(awk "BEGIN{printf \"%.3f\", $timeout_ms / 1000}")

if ! command -v curl >/dev/null 2>&1; then
  echo "curl not found; install curl with HTTP/2 support" >&2
  exit 1
fi
features=$(curl --version 2>/dev/null)
if ! printf '%s\n' "$features" | grep -q 'HTTP2'; then
  echo "curl lacks HTTP/2 support; install libcurl with nghttp2" >&2
  exit 1
fi
if [ "$mode" = h3 ] && ! printf '%s\n' "$features" | grep -q 'HTTP3'; then
  echo "curl lacks HTTP/3 support; install libcurl with nghttp3/ngtcp2" >&2
  exit 1
fi

case "$mode" in
  h2c)
    url="http://$host:$port$path"
    expected=2
    flags=(--http2-prior-knowledge)
    ;;
  h2)
    url="https://$server_name:$port$path"
    expected=2
    flags=(--http2 --cacert "$cert" --resolve "$server_name:$port:127.0.0.1")
    ;;
  h3)
    url="https://$server_name:$port$path"
    expected=3
    flags=(--http3 --cacert "$cert" --resolve "$server_name:$port:127.0.0.1")
    ;;
  tls)
    url="https://$server_name:$port$path"
    expected=1.1
    flags=(--http1.1 --cacert "$cert" --resolve "$server_name:$port:127.0.0.1")
    ;;
  *)
    echo "unknown BENCH_MODE $mode (want h2c, h2, h3 or tls)" >&2
    exit 2
    ;;
esac

if [ "$mode" != h2c ] && [ ! -s "$cert" ]; then
  echo "$mode needs BENCH_CERT to point at the CA certificate" >&2
  exit 1
fi

flags+=(--parallel --parallel-max "$conns" --max-time "$max_time"
  --silent --output /dev/null --write-out '%{http_version} %{http_code} %{time_total}\n')

urls=()
i=0
while [ "$i" -lt "$batch" ]; do urls+=("$url"); i=$((i + 1)); done

raw=$(mktemp /tmp/jsrex-curl-XXXXXX.raw)
times=$(mktemp /tmp/jsrex-curl-XXXXXX.times)
cleanup() { rm -f "$raw" "$times"; }
trap cleanup EXIT

start=$(date +%s.%N)
attempts=0
while :; do
  elapsed=$(awk -v s="$start" -v n="$(date +%s.%N)" 'BEGIN{print n - s}')
  if awk -v e="$elapsed" -v d="$dur" 'BEGIN{exit !(e * 1000 >= d)}'; then break; fi
  curl "${flags[@]}" "${urls[@]}" >> "$raw" 2>/dev/null
  attempts=$((attempts + batch))
done
end=$(date +%s.%N)
seconds=$(awk -v s="$start" -v n="$end" 'BEGIN{printf "%.3f", n - s}')

valid=$(awk -v want="$expected" '$1 == want && $2 == 200' "$raw" | wc -l)
errors=$((attempts - valid))
awk -v want="$expected" '$1 == want && $2 == 200 {print $3}' "$raw" | sort -n > "$times"

percentile() {
  awk -v p="$1" '{a[NR] = $1} END {
    if (NR == 0) { print 0; exit }
    i = int(NR * p + 0.999)
    if (i < 1) i = 1
    printf "%.0f", a[i] * 1000000
  }' "$times"
}

p50=$(percentile 0.5)
p99=$(percentile 0.99)
rps=$(awk -v r="$valid" -v s="$seconds" 'BEGIN{ if (s > 0) printf "%.0f", r / s; else print 0 }')

echo "protocol=$mode requests=$valid seconds=$seconds rps=$rps errors=$errors p50_us=$p50 p99_us=$p99 concurrency=$conns batch=$batch samples=$valid client=curl"
