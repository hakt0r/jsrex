#!/usr/bin/env python3
"""Group a process's mappings by size so arena allocations are obvious."""
import collections
import subprocess
import sys

pid = sys.argv[1]
text = subprocess.run(
    ["cat", f"/proc/{pid}/smaps"], capture_output=True, text=True, check=True
).stdout

buckets = collections.Counter()
rss = collections.Counter()
size = perms = None
counts = collections.Counter()
for line in text.splitlines():
    if line and line[0].isdigit() or (len(line) > 8 and line[8] == "-"):
        fields = line.split()
        if len(fields) >= 5 and "-" in fields[0]:
            size = None
            perms = fields[1]
            continue
    if line.startswith("Size:"):
        size = int(line.split()[1]) // 1024
    elif line.startswith("Rss:") and size is not None:
        key = (size, perms)
        buckets[key] += 1
        rss[key] += int(line.split()[1]) // 1024

print("mappings grouped by virtual size / perms, top 15 by RSS")
for (mb, perm), n in sorted(rss.items(), key=lambda kv: -kv[1])[:15]:
    print(f"{n:>7} MB rss  {buckets[(mb, perm)]:>5} x {mb:>5} MB  {perm}")

limits = collections.Counter()
for (mb, perm), n in buckets.items():
    if mb >= 1:
        limits[(mb, perm)] = n
print("\nmappings >= 1 MB (count x size):")
for (mb, perm), n in sorted(limits.items(), key=lambda kv: -kv[1])[:15]:
    print(f"{n:>5} x {mb:>5} MB  {perm}")
