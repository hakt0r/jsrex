#!/usr/bin/env python3
"""Run the workspace test binaries in parallel.

cargo runs one test binary at a time, so a workspace with ~80 integration
binaries spends its wall clock waiting on the slowest binary in each slot.
This discovers the same binaries with `cargo test --no-run`, then schedules
them on a worker pool: every binary keeps its own test harness, and each
harness runs single-threaded because parallelism now lives between binaries.
"""

import argparse
import concurrent.futures
import json
import os
import subprocess
import sys
import time

CARGO = os.environ.get("CARGO", "cargo")


def artifact(exe, package, target):
    kinds = target.get("kind") or []
    if not exe or target.get("test") is not True:
        return None
    if "bin" in kinds and "test" not in kinds:
        return None
    return {
        "exe": exe,
        "package": package,
        "name": target.get("name", ""),
        "kind": ",".join(kinds),
    }


def discover(extra):
    cmd = [CARGO, "test", "--no-run", "--message-format=json", *extra]
    probe = subprocess.run(cmd, capture_output=True, text=True)
    if probe.returncode != 0:
        sys.stderr.write(probe.stderr)
        return None
    bins = []
    for line in probe.stdout.splitlines():
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if msg.get("reason") != "compiler-artifact":
            continue
        found = artifact(msg.get("executable"), msg.get("package_id", ""), msg.get("target") or {})
        if found:
            bins.append(found)
    return bins


def short_package(package_id):
    return package_id.split("/")[-1].split("#")[0]


def run_one(bin, args, timeout, threads):
    cmd = [bin["exe"], "--test-threads=%d" % threads, *args]
    started = time.time()
    try:
        done = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        ok = done.returncode == 0
        output = done.stdout + done.stderr
    except subprocess.TimeoutExpired as expired:
        ok = False
        output = (expired.stdout or b"").decode(errors="replace") if isinstance(expired.stdout, bytes) else (expired.stdout or "")
        output += "\ntimed out after %ds\n" % timeout
    return {**bin, "ok": ok, "elapsed": time.time() - started, "output": output}


def summarize(line):
    for text in line.splitlines():
        if text.startswith("test result:"):
            return text.replace("test result: ", "").strip()
    return ""


def report(results):
    slow = sorted(results, key=lambda r: r["elapsed"], reverse=True)
    for done in slow:
        mark = "ok  " if done["ok"] else "FAIL"
        print("%s %6.2fs  %-28s %-22s %s" % (mark, done["elapsed"], short_package(done["package"]), done["name"], summarize(done["output"])))
    failed = [r for r in results if not r["ok"]]
    for failure in failed:
        print("\n=== %s %s ===" % (short_package(failure["package"]), failure["name"]))
        print(failure["output"].rstrip())
    return failed


def main():
    parser = argparse.ArgumentParser(description="run workspace test binaries in parallel")
    parser.add_argument("-p", "--package", action="append", dest="packages")
    parser.add_argument("-j", "--jobs", type=int, default=4)
    parser.add_argument("--threads", type=int, default=0, help="test threads per binary (default: cores / jobs)")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--filter", default="")
    parser.add_argument("--bail", action="store_true")
    known, passthrough = parser.parse_known_args()

    select = []
    for name in known.packages or []:
        select += ["-p", name]
    bins = discover(select)
    if bins is None:
        return 1
    if not bins:
        print("no test binaries found")
        return 0

    args = [arg for arg in passthrough if arg != "--"]
    if known.filter:
        args.append(known.filter)

    jobs = min(known.jobs, len(bins))
    threads = known.threads or max(1, (os.cpu_count() or 4) // jobs)
    started = time.time()
    print("running %d test binaries: %d workers x %d threads" % (len(bins), jobs, threads))
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
        futures = [pool.submit(run_one, bin, args, known.timeout, threads) for bin in bins]
        for future in concurrent.futures.as_completed(futures):
            done = future.result()
            results.append(done)
            if not done["ok"] and known.bail:
                for pending in futures:
                    pending.cancel()
                break

    failed = report(results)
    print("\n%d binaries, %d failed, %.1fs wall" % (len(results), len(failed), time.time() - started))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
