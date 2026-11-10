#!/bin/sh
# One request per app host, so a single broken app is obvious.
set -u
for host in hazel.example www.hazel.example cv.hazel.example lemon.example www.lemon.example apricot.example www.apricot.example \
  infra.example www.infra.example indigo.example www.indigo.example koala.example www.koala.example \
  compl-ai.hazel.example auth.hazel.example acid.hazel.example echo.hazel.example; do
  printf '%s\t' "$host"
  curl -sS -o /dev/null -w '%{http_version}\t%{http_code}\t%{time_total}\n' --max-time 8 "https://$host/"
done
