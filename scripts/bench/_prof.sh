#!/bin/sh
pkill -f _tls_server.mjs 2>/dev/null
cfg=$(mktemp -d /tmp/jsrex-prof-config.XXXXXX)
printf '%s\n' '{"tls":{"ktls":"off"}}' > "$cfg/config.json"
PORT=18444 MODE=hello SIZE=0 CERT=/tmp/jsrex-ec-cert.pem KEY=/tmp/jsrex-ec-key.pem JSREX_CONFIG_DIR="$cfg" \
  target/release/jsrex run scripts/bench/_tls_server.mjs >/tmp/jsrex-prof-server.log 2>&1 &
server=$!
sleep 1
LG_TLS=1 LG_KTLS=0 LG_THREADS=1 LG_SNI=localhost LG_WARMUP_MS=1500 \
  target/release/rt-bench 127.0.0.1 18444 32 5000 1 &
client=$!
sleep 0.4
perf record -o /tmp/perf.data -F 999 -g --call-graph fp -p "$server" -- sleep 5 >/tmp/perf.log 2>&1 &
perfpid=$!
wait "$client"
wait "$perfpid"
kill "$server" 2>/dev/null
echo '--- server log ---'
cat /tmp/jsrex-prof-server.log
