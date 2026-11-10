#!/bin/sh
# Ask every host over HTTP/3 and HTTP/2 so a protocol gap is visible.
set -u
for host in hazel.example www.hazel.example cv.hazel.example lemon.example www.lemon.example apricot.example www.apricot.example \
  infra.example www.infra.example indigo.example www.indigo.example koala.example www.koala.example \
  compl-ai.hazel.example auth.hazel.example acid.hazel.example; do
  h3=$(curl -sS -o /dev/null -w '%{http_version} %{http_code}' --max-time 10 --http3 "https://$host/" 2>&1 | tail -1)
  h2=$(curl -sS -o /dev/null -w '%{http_version} %{http_code}' --max-time 10 --http2 "https://$host/" 2>&1 | tail -1)
  printf '%-22s h3[%s]  h2[%s]\n' "$host" "$h3" "$h2"
done
