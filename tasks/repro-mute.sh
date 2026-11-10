#!/bin/sh
# Reproduce the gateway mute: concurrent HTTP/2 GETs, then a health check.
# Usage: jsrex task repro-mute [count] [url]
set -u
count=${1:-512}
url=${2:-https://hazel.example/_health}
i=0
while [ "$i" -lt "$count" ]; do
  curl -s -o /dev/null --http2 -k --max-time 10 "$url" &
  i=$((i + 1))
done
wait
curl -s -o /dev/null -w 'health %{http_code} %{time_total}\n' --max-time 5 -k https://hazel.example/_health
