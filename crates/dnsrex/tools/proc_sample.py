#!/usr/bin/env python3
import os
import sys
import time

pid = int(sys.argv[1])
seconds = float(sys.argv[2])
end = time.time() + seconds
while time.time() < end:
    status = open(f"/proc/{pid}/status").read()
    rss = next(int(line.split()[1]) for line in status.splitlines() if line.startswith("VmRSS:"))
    threads = next(int(line.split()[1]) for line in status.splitlines() if line.startswith("Threads:"))
    fds = len(os.listdir(f"/proc/{pid}/fd"))
    print(f"{time.time():.3f} {rss} {threads} {fds}", flush=True)
    time.sleep(1)
