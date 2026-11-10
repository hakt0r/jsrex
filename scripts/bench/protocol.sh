#!/usr/bin/env bash
# Benchmark the runtime's HTTP/2 (h2c or h2 over TLS) and HTTP/3 (QUIC)
# hello-world path. Same body, same pinning and repeat conventions as http.sh:
# the server owns ONE core, the jsrex load client owns cores 3-15.
#
#   PROTOCOL=h2c bash scripts/bench/protocol.sh
#   PROTOCOL=h2   bash scripts/bench/protocol.sh
#   PROTOCOL=h3   bash scripts/bench/protocol.sh
#   PROTOCOL=h2c CONNS=64 REPS=3 DUR_MS=2000 bash scripts/bench/protocol.sh
#
# CONNS is the number of simultaneous connections (and, with curl, parallel
# streams). The in-house h2 client now reuses one persistent connection per
# worker, so a sustained loop is real; it still carries one request in flight
# per connection, so DEPTH stays 1. DEPTH>1 fails here instead of pretending
# otherwise.
#
# CLIENT=jsrex uses the runtime's own fetch/quicFetch client; CLIENT=curl uses
# curl's multiplexed h2/h3 client. h2c/h2/h3 all default to jsrex: the in-house
# h2 client parks and reuses sessions keyed by (scheme, host, port, alpn).
#
# Overridable: PROTOCOL (h2c), CLIENT (jsrex), CONNS (64), DUR_MS (4000),
# WARMUP_MS (0), REQUEST_TIMEOUT_MS (3000), REPS (1), DEPTH (1),
# SERVER_CORE (2), LOAD_CORES (3-15), PORT, CERT, KEY, CA, CA_KEY,
# BENCH_SERVER_NAME (localhost), JSREX_CLI.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

protocol=${PROTOCOL:-h2c}
case "$protocol" in
  h2c) default_port=18081; server=benches/compare/h2c.mjs ;;
  h2)  default_port=18443; server=benches/compare/h2.mjs ;;
  h3)  default_port=18443; server=benches/compare/quic.mjs ;;
  *)   echo "PROTOCOL must be h2c, h2 or h3 (got '$protocol')" >&2; exit 2 ;;
esac

default_client=jsrex
client=${CLIENT:-$default_client}
port=${PORT:-$default_port}
conns=${CONNS:-64}
dur=${DUR_MS:-4000}
warmup=${WARMUP_MS:-0}
request_timeout=${REQUEST_TIMEOUT_MS:-3000}
reps=${REPS:-1}
depth=${DEPTH:-1}
server_core=${SERVER_CORE:-2}
load_cores=${LOAD_CORES:-3-15}
server_name=${BENCH_SERVER_NAME:-localhost}
cert_set=${CERT:-}
key_set=${KEY:-}
ca_set=${CA:-}
cert=${cert_set:-/tmp/jsrex-bench-cert.pem}
key=${key_set:-/tmp/jsrex-bench-key.pem}
ca=${ca_set:-/tmp/jsrex-bench-ca.pem}
ca_key=${CA_KEY:-/tmp/jsrex-bench-ca.key}
csr=${CSR:-/tmp/jsrex-bench.csr}

case "$client" in
  jsrex|curl) ;;
  *) echo "CLIENT must be jsrex or curl (got '$client')" >&2; exit 2 ;;
esac

if [ "$depth" -ne 1 ]; then
  echo "DEPTH=$depth is not supported: the client carries one request in flight per connection." >&2
  echo "Use CONNS to set simultaneous connections; connections are reused across sequential requests." >&2
  exit 2
fi

jsex_bin=${JSREX_CLI:-}
if [ -z "$jsex_bin" ]; then
  for cand in \
    "$root/target/release/jsrex" \
    "$root/target/debug/jsrex" \
    /home/anx/.cache/jsrex-target-K/release/jsrex; do
    if [ -x "$cand" ]; then jsex_bin=$cand; break; fi
  done
fi
if [ -z "$jsex_bin" ] || [ ! -x "$jsex_bin" ]; then
  echo "jsrex not built or not executable; run: cargo build -p rt-cli" >&2
  exit 1
fi

ensure_cert() {
  if [ -n "$cert_set" ] || [ -n "$key_set" ] || [ -n "$ca_set" ]; then
    if [ -s "$cert" ] && [ -s "$key" ] && [ -s "$ca" ]; then return 0; fi
    echo "CERT, KEY and CA must all point at existing PEM files" >&2
    return 1
  fi
  if [ -s "$cert" ] && [ -s "$key" ] && [ -s "$ca" ]; then return 0; fi
  if ! command -v openssl >/dev/null 2>&1; then
    echo "$protocol needs a TLS certificate and openssl was not found." >&2
    echo "Pass CERT=/path/server.pem KEY=/path/server.key CA=/path/ca.pem or install openssl." >&2
    return 1
  fi
  openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 1 \
    -keyout "$ca_key" -out "$ca" -subj "/CN=jsrex-bench-ca" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" >/dev/null 2>&1
  openssl req -new -newkey rsa:2048 -sha256 -nodes \
    -keyout "$key" -out "$csr" -subj "/CN=$server_name" \
    -addext "subjectAltName=DNS:$server_name,IP:127.0.0.1" \
    -addext "extendedKeyUsage=serverAuth" \
    -addext "keyUsage=critical,digitalSignature,keyEncipherment" >/dev/null 2>&1
  openssl x509 -req -in "$csr" -CA "$ca" -CAkey "$ca_key" -CAcreateserial \
    -days 1 -sha256 -copy_extensions copy -out "$cert" >/dev/null 2>&1
  rm -f "$csr" "$ca.srl"
}

if ! command -v taskset >/dev/null 2>&1; then
  echo "taskset not found; install util-linux to pin the server and client cores" >&2
  exit 1
fi

client_cert=""
if [ "$protocol" != h2c ]; then
  ensure_cert
  client_cert=$ca
fi

log=/tmp/jsrex-bench-$protocol.log
: > "$log"
server_env=(BENCH_PORT="$port")
if [ "$protocol" != h2c ]; then server_env+=(BENCH_CERT="$cert" BENCH_KEY="$key"); fi

t0=$(date +%s.%N)
taskset -c "$server_core" env "${server_env[@]}" "$jsex_bin" run "$server" >"$log" 2>&1 &
pid=$!
cleanup() {
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}
trap cleanup EXIT

i=0
ready=0
while [ "$i" -lt 600 ]; do
  if grep -q "listening:" "$log"; then ready=1; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then break; fi
  sleep 0.05
  i=$((i + 1))
done
if [ "$ready" -ne 1 ]; then
  echo "$protocol server failed to bind:" >&2
  sed 's/^/  /' "$log" >&2
  exit 1
fi
t1=$(date +%s.%N)
cold_ms=$(awk "BEGIN{printf \"%.1f\", ($t1 - $t0) * 1000}")

rss_idle=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
cpu0=$(awk '{print $14 + $15}' "/proc/$pid/stat")

echo "protocol=$protocol client=$client cold_start_ms=$cold_ms rss_idle_kb=$rss_idle"
echo "server_core=$server_core load_cores=$load_cores conns=$conns dur_ms=$dur reps=$reps"
echo "--- load ---"

rps_file=/tmp/jsrex-bench-$protocol-rps.txt
: > "$rps_file"
r=1
while [ "$r" -le "$reps" ]; do
  if [ "$client" = curl ]; then
    out=$(taskset -c "$load_cores" env \
      BENCH_MODE="$protocol" BENCH_HOST=127.0.0.1 BENCH_PORT="$port" BENCH_PATH=/ \
      BENCH_CONNS="$conns" BENCH_DUR_MS="$dur" \
      BENCH_REQUEST_TIMEOUT_MS="$request_timeout" \
      BENCH_CERT="$client_cert" BENCH_SERVER_NAME="$server_name" \
      bash scripts/bench/curl_client.sh)
  else
    out=$(taskset -c "$load_cores" env \
      BENCH_MODE="$protocol" BENCH_HOST=127.0.0.1 BENCH_PORT="$port" BENCH_PATH=/ \
      BENCH_CONNS="$conns" BENCH_DUR_MS="$dur" BENCH_WARMUP_MS="$warmup" \
      BENCH_REQUEST_TIMEOUT_MS="$request_timeout" \
      BENCH_CERT="$client_cert" BENCH_SERVER_NAME="$server_name" \
      "$jsex_bin" run scripts/bench/protocol_client.mjs)
  fi
  printf 'run %2d  %s\n' "$r" "$out"
  rps=$(printf '%s\n' "$out" | sed -n 's/.*rps=\([0-9]*\).*/\1/p')
  [ -n "$rps" ] && printf '%s\n' "$rps" >> "$rps_file"
  r=$((r + 1))
done

rss_load=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
cpu1=$(awk '{print $14 + $15}' "/proc/$pid/stat")
cores=$(awk "BEGIN{printf \"%.3f\", ($cpu1 - $cpu0) / 100 / $dur * 1000}")
echo "rss_load_kb=$rss_load server_cpu_cores=$cores"

count=$(wc -l < "$rps_file")
if [ "$count" -gt 1 ]; then
  med=$(sort -n "$rps_file" | sed -n "$(( (count + 1) / 2 ))p")
  printf 'n=%s median_rps=%s\n' "$count" "$med"
fi
