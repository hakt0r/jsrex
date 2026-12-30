#!/bin/sh
# Print the process heap and total RSS, so growth can be attributed between runs.
# Usage: jsrex task heap [user@host]
set -u
target=${1:-${JSREX_HEAP_HOST:-root@example.com}}
ssh "$target" 'P=$(systemctl show jsrex -p MainPID --value); echo -n "heap "; grep -A2 "\[heap\]" /proc/$P/smaps | grep -E "^(Size|Rss):" | tr "\n" " "; echo; grep -E "^Rss:" /proc/$P/smaps_rollup'
