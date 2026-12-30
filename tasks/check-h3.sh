#!/bin/sh
# Ask every host over HTTP/3 and HTTP/2 so a protocol gap is visible.
set -u
hosts=${HOSTS:-"example.com www.example.com"}
for host in $hosts; do
  h3=$(curl -sS -o /dev/null -w '%{http_version} %{http_code}' --max-time 10 --http3 "https://$host/" 2>&1 | tail -1)
  h2=$(curl -sS -o /dev/null -w '%{http_version} %{http_code}' --max-time 10 --http2 "https://$host/" 2>&1 | tail -1)
  printf '%-22s h3[%s]  h2[%s]\n' "$host" "$h3" "$h2"
done
