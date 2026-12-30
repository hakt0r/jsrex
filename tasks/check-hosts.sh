#!/bin/sh
# One request per app host, so a single broken app is obvious.
set -u
hosts=${HOSTS:-"example.com www.example.com"}
for host in $hosts; do
  printf '%s\t' "$host"
  curl -sS -o /dev/null -w '%{http_version}\t%{http_code}\t%{time_total}\n' --max-time 8 "https://$host/"
done
