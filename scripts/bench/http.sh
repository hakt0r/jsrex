#!/usr/bin/env bash
# Measure the jsrex hello-world HTTP server: RPS (server pinned to ONE core),
# RSS, server CPU, and cold start.
#
#   bash scripts/bench/http.sh
#
# Overridable: CONNS, DUR_MS, DEPTH, SERVER_CORE, LOAD_CORES, JSREX_CLI, BENCH_BIN.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

bin=${JSREX_CLI:-}
if [ -z "$bin" ]; then
  for cand in /home/anx/.cache/jsrex-target-K/release/jsrex "$root/target/release/jsrex"; do
    if [ -x "$cand" ]; then bin=$cand; break; fi
  done
fi
gen=${BENCH_BIN:-/home/anx/.cache/jsrex-target-K/release/rt-bench}
port=18080
conns=${CONNS:-128}
dur=${DUR_MS:-5000}
depth=${DEPTH:-1}
server_core=${SERVER_CORE:-2}
load_cores=${LOAD_CORES:-3-15}

if [ ! -x "$gen" ]; then
  echo "rt-bench not built; run: CARGO_TARGET_DIR=/home/anx/.cache/jsrex-target-K cargo build --release -p rt-bench" >&2
  exit 1
fi

log=/tmp/jsrex-bench-server.log
: > "$log"

t0=$(date +%s.%N)
taskset -c "$server_core" "$bin" run "$root/examples/bench_serve.js" >"$log" 2>&1 &
pid=$!

i=0
while [ "$i" -lt 400 ]; do
  if grep -q "listening:" "$log"; then break; fi
  if ! kill -0 "$pid" 2>/dev/null; then echo "server exited:"; cat "$log"; exit 1; fi
  sleep 0.02
  i=$((i + 1))
done
t1=$(date +%s.%N)
cold_ms=$(awk "BEGIN{printf \"%.1f\", ($t1 - $t0) * 1000}")

rss_idle=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
cpu0=$(awk '{print $14 + $15}' "/proc/$pid/stat")

echo "cold_start_ms=$cold_ms rss_idle_kb=$rss_idle server_core=$server_core conns=$conns dur_ms=$dur"
echo "--- load (server on core $server_core, generator on cores $load_cores) ---"
taskset -c "$load_cores" "$gen" 127.0.0.1 "$port" "$conns" "$dur" "$depth"

rss_load=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
cpu1=$(awk '{print $14 + $15}' "/proc/$pid/stat")
cores=$(awk "BEGIN{printf \"%.3f\", ($cpu1 - $cpu0) / 100 / $dur * 1000}")
echo "rss_load_kb=$rss_load server_cpu_cores=$cores"

kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
