#!/usr/bin/env bash
# Repeat one runtime at one (mode, depth, conns) many times against a single
# long-lived server process, to separate the stable throughput mode from the
# run-to-run spread. Same client, server core and load cores as compare.sh.
#
#   RUNTIME=jsrex DEPTH=8 CONNS=512 REPS=10 bash scripts/bench/repeat.sh
#
# Overridable: RUNTIME (node bun deno jsrex), DEPTH (8), CONNS (512),
# DUR_MS (4000), REPS (9), SERVER_CORE (2), LOAD_CORES (3-15), PORT (18080),
# WARMUP (1), JSREX_CLI, BENCH_BIN.
set -uo pipefail
export LC_ALL=C

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

runtime=${RUNTIME:-jsrex}
depth=${DEPTH:-8}
conns=${CONNS:-512}
dur=${DUR_MS:-4000}
reps=${REPS:-9}
warmup=${WARMUP:-1}
port=${PORT:-18080}
server_core=${SERVER_CORE:-2}
load_cores=${LOAD_CORES:-3-15}

gen=${BENCH_BIN:-/home/anx/.cache/jsrex-target-JSX/release/rt-bench}
jsex_bin=${JSREX_CLI:-/home/anx/.cache/jsrex-target-JSX/release/jsrex}
log=/tmp/jsrex-repeat-server.log

if [ ! -x "$gen" ]; then
  echo "rt-bench not found at $gen" >&2
  exit 1
fi

port_ready() {
  curl -s -o /dev/null --max-time 1 "http://127.0.0.1:$port/" 2>/dev/null
}

start_server() {
  : > "$log"
  case "$runtime" in
    node)  taskset -c "$server_core" node  benches/compare/node.mjs     >"$log" 2>&1 & ;;
    bun)   taskset -c "$server_core" bun   benches/compare/bun.mjs      >"$log" 2>&1 & ;;
    deno)  taskset -c "$server_core" deno run --allow-net benches/compare/deno.mjs >"$log" 2>&1 & ;;
    jsrex) taskset -c "$server_core" "$jsex_bin" run benches/compare/jsrex.mjs >"$log" 2>&1 & ;;
    *) echo "unknown runtime $runtime" >&2; return 1 ;;
  esac
  server_pid=$!
  local i=0
  while [ "$i" -lt 600 ]; do
    if port_ready; then return 0; fi
    if ! kill -0 "$server_pid" 2>/dev/null; then
      echo "  !! $runtime exited before binding:"; sed 's/^/     /' "$log"; return 1
    fi
    sleep 0.05; i=$((i + 1))
  done
  echo "  !! $runtime did not bind"; return 1
}

stop_server() {
  kill "$server_pid" 2>/dev/null || true
  wait "$server_pid" 2>/dev/null || true
  local i=0
  while [ "$i" -lt 40 ] && port_ready; do sleep 0.05; i=$((i + 1)); done
}

mode=$([ "$depth" -le 1 ] && echo serial || echo pipeline)
echo "runtime=$runtime mode=$mode depth=$depth conns=$conns dur_ms=$dur reps=$reps server_core=$server_core load_cores=$load_cores"

start_server || exit 1

k=0
while [ "$k" -lt "$warmup" ]; do
  taskset -c "$load_cores" "$gen" 127.0.0.1 "$port" "$conns" "$dur" "$depth" >/dev/null 2>&1
  k=$((k + 1))
done

rps_file=/tmp/jsrex-repeat-rps.txt
: > "$rps_file"
r=1
while [ "$r" -le "$reps" ]; do
  out=$(taskset -c "$load_cores" "$gen" 127.0.0.1 "$port" "$conns" "$dur" "$depth")
  rps=$(printf '%s\n' "$out" | sed -n 's/.*rps=\([0-9]*\).*/\1/p')
  err=$(printf '%s\n' "$out" | sed -n 's/.*errors=\([0-9]*\).*/\1/p')
  printf 'run %2d  %s\n' "$r" "$out"
  [ -n "$rps" ] && printf '%s\n' "$rps" >> "$rps_file"
  r=$((r + 1))
done

stop_server

echo "--- sorted rps:"
sort -n "$rps_file" | tr '\n' ' '
echo
count=$(wc -l < "$rps_file")
if [ "$count" -gt 0 ]; then
  med=$(sort -n "$rps_file" | sed -n "$(( (count + 1) / 2 ))p")
  lo=$(sort -n "$rps_file" | sed -n '1p')
  hi=$(sort -n "$rps_file" | sed -n "${count}p")
  fast=$(awk '$1 >= 450000' "$rps_file" | wc -l)
  printf 'n=%s min=%s median=%s max=%s fast=%s/%s spread=%.1f%%\n' "$count" "$lo" "$med" "$hi" "$fast" "$count" \
    "$(awk -v lo="$lo" -v hi="$hi" 'BEGIN{ if(lo>0) printf "%.1f", (hi-lo)*100.0/lo; else print 0 }')"
fi
