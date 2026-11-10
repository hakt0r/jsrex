#!/usr/bin/env bash
# Fair, reproducible hello-world HTTP/1.1 comparison: jsrex vs Node vs Bun vs
# Deno. Same tiny body, same port, same keep-alive, one process each, pinned to
# ONE core (default: core 2). The load generator is `rt-bench`, the io_uring
# client on cores 3-15, so the timed server never shares a core with the client.
#
#   bash scripts/bench/compare.sh                        # serial, depth 1
#   DEPTH=8 bash scripts/bench/compare.sh                # pipelined, depth 8
#   DEPTH=16 CONNS="64 256 512" bash scripts/bench/compare.sh
#
# By default pipelining is used because it probes the server's throughput
# ceiling rather than the round-trip time. `DEPTH=1` is the serial
# (one-in-flight) reference. The same client, mode and depth are used for every
# runtime.
#
# Overridable: CONNS ("64 256 512 1024"), DUR_MS (4000), DEPTH (8),
# SERVER_CORE (2), LOAD_CORES (3-15), PORT (18080), RUNTIMES (space-separated
# subset of "node bun deno jsrex"), JSREX_CLI, BENCH_BIN, LG_THREADS.
set -uo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

gen=${BENCH_BIN:-/home/anx/.cache/jsrex-target-K/release/rt-bench}
port=${PORT:-18080}
dur=${DUR_MS:-4000}
depth=${DEPTH:-8}
conns_list=${CONNS:-"64 256 512 1024"}
server_core=${SERVER_CORE:-2}
load_cores=${LOAD_CORES:-3-15}
runtimes=${RUNTIMES:-"node bun deno jsrex"}

# Prefer an explicitly configured binary, then the cache target, then the repo
# target, so a fresh build in either location works.
if [ ! -x "$gen" ]; then
  for cand in "$root/target/release/rt-bench" /home/anx/.cache/jsrex-target-K/release/rt-bench; do
    if [ -x "$cand" ]; then gen=$cand; break; fi
  done
fi
if [ ! -x "$gen" ]; then
  echo "rt-bench not built; run: CARGO_TARGET_DIR=/home/anx/.cache/jsrex-target-K cargo build --release -p rt-bench" >&2
  exit 1
fi

jsex_bin=${JSREX_CLI:-}
if [ -z "$jsex_bin" ]; then
  for cand in \
    /home/anx/.cache/jsrex-target-K/release/jsrex \
    "$root/target/release/jsrex" \
    "$root/target/debug/jsrex"; do
    if [ -x "$cand" ]; then jsex_bin=$cand; break; fi
  done
fi

log=/tmp/jsrex-compare-server.log
results=/tmp/jsrex-compare-results.tsv
: > "$results"

port_ready() {
  curl -s -o /dev/null --max-time 1 "http://127.0.0.1:$port/" 2>/dev/null
}

start_server() {
  local rt=$1
  : > "$log"
  case "$rt" in
    node)  taskset -c "$server_core" node  benches/compare/node.mjs     >"$log" 2>&1 & ;;
    bun)   taskset -c "$server_core" bun   benches/compare/bun.mjs      >"$log" 2>&1 & ;;
    deno)  taskset -c "$server_core" deno run --allow-net benches/compare/deno.mjs >"$log" 2>&1 & ;;
    jsrex) taskset -c "$server_core" "$jsex_bin" run benches/compare/jsrex.mjs >"$log" 2>&1 & ;;
    *) return 1 ;;
  esac
  server_pid=$!

  local i=0
  while [ "$i" -lt 600 ]; do
    if port_ready; then return 0; fi
    if ! kill -0 "$server_pid" 2>/dev/null; then
      echo "  !! $rt exited before binding:"
      sed 's/^/     /' "$log"
      return 1
    fi
    sleep 0.05
    i=$((i + 1))
  done
  echo "  !! $rt did not bind port $port in time"
  sed 's/^/     /' "$log"
  return 1
}

stop_server() {
  kill "$server_pid" 2>/dev/null || true
  wait "$server_pid" 2>/dev/null || true
  # Belt and braces: make sure the port is free for the next runtime.
  local i=0
  while [ "$i" -lt 40 ] && port_ready; do sleep 0.05; i=$((i + 1)); done
}

mode=$([ "$depth" -le 1 ] && echo serial || echo pipeline)
echo "port=$port server_core=$server_core load_cores=$load_cores dur_ms=$dur mode=$mode depth=$depth conns=\"$conns_list\""
echo "jsrex_bin=$jsex_bin rt-bench=$gen"
echo

for rt in $runtimes; do
  echo "=== $rt ==="
  if ! start_server "$rt"; then
    printf '%s\t%s\t%s\t%s\n' "$rt" "NA" "NA" "server-failed" >> "$results"
    continue
  fi
  best_rps=0
  best_conns=0
  best_err=0
  failed=0
  for c in $conns_list; do
    out=$(taskset -c "$load_cores" "$gen" 127.0.0.1 "$port" "$c" "$dur" "$depth")
    rps=$(printf '%s\n' "$out" | sed -n 's/.*rps=\([0-9]*\).*/\1/p')
    err=$(printf '%s\n' "$out" | sed -n 's/.*errors=\([0-9]*\).*/\1/p')
    echo "  conns=$c  $out"
    if [ -z "$rps" ]; then failed=1; continue; fi
    if [ "$rps" -gt "$best_rps" ]; then
      best_rps=$rps; best_conns=$c; best_err=$err
    fi
  done
  stop_server
  if [ "$failed" = 1 ] && [ "$best_rps" = 0 ]; then
    printf '%s\t%s\t%s\t%s\n' "$rt" "NA" "NA" "load-failed" >> "$results"
  else
    printf '%s\t%s\t%s\t%s\n' "$rt" "$best_rps" "$best_conns" "$best_err" >> "$results"
  fi
  echo
done

echo "============================= COMPARISON ============================="
printf 'mode=%s depth=%s (same client, mode and depth for every runtime)\n' "$mode" "$depth"
printf '%-8s %14s %10s %8s\n' "runtime" "best RPS" "best conns" "errors"
printf '%-8s %14s %10s %8s\n' "-------" "--------" "----------" "------"
for rt in node bun deno jsrex; do
  row=$(grep -P "^$rt\t" "$results" || true)
  [ -z "$row" ] && continue
  rps=$(printf '%s' "$row" | cut -f2)
  c=$(printf '%s' "$row" | cut -f3)
  e=$(printf '%s' "$row" | cut -f4)
  printf '%-8s %14s %10s %8s\n' "$rt" "$rps" "$c" "$e"
done
echo "======================================================================"
