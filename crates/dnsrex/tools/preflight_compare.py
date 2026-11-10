#!/usr/bin/env python3
import json
import subprocess
import sys

DNSREX = "/usr/local/bin/dnsrex"
TOKEN = "/etc/dnsrex/control.token"
OLD = "203.0.113.10"
TYPES = {"=": "A", "+": "A", "6": "AAAA", "3": "AAAA", "&": "NS", "C": "CNAME", "@": "MX", "'": "TXT", "S": "SRV", "^": "PTR", ".": "SOA"}


def zone():
    out = subprocess.run([DNSREX, "zone", "--server", "127.0.0.1:8053", "--token-file", TOKEN, "--json"],
                         capture_output=True, text=True, check=True).stdout
    return json.loads(out)["text"]


def pairs(text):
    seen = set()
    for line in text.splitlines():
        line = line.strip()
        if not line or line[0] not in TYPES:
            continue
        owner = line[1:].strip().split(":", 1)[0].lower()
        seen.add((owner, TYPES[line[0]]))
    return sorted(seen)


def dig(server, name, rtype, port=None):
    cmd = ["dig", f"@{server}"]
    if port:
        cmd += ["-p", str(port)]
    cmd += [name, rtype, "+short", "+time=3", "+tries=2"]
    out = subprocess.run(cmd, capture_output=True, text=True).stdout
    return sorted(line.strip() for line in out.splitlines() if line.strip())


def main():
    text = zone()
    mismatches = []
    checked = 0
    for name, rtype in pairs(text):
        if rtype == "SOA":
            continue
        old = dig(OLD, name, rtype)
        new = dig("127.0.0.1", name, rtype, 5353)
        checked += 1
        if old != new:
            mismatches.append((name, rtype, old, new))
    print(f"checked {checked} record queries, {len(mismatches)} mismatches")
    for name, rtype, old, new in mismatches:
        print(f"DIFF {name} {rtype}\n  old: {old}\n  new: {new}")
    return 1 if mismatches else 0


if __name__ == "__main__":
    sys.exit(main())
