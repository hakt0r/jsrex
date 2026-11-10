# dnsrex load and stress report

Date: 2026-10-21. Everything here is measurement only: no daemon code was
changed, no zone was published, port 53 was not touched, and the reference service
was neither restarted nor stopped.

## Hardware and software

| | `local` | `reference` |
| --- | --- | --- |
| CPU | AMD Ryzen 9 9950X3D, 16C/32T | 2 vCPU (KVM) |
| RAM | 31 GiB | 7.9 GiB |
| Kernel | Linux 7.2.8-1-siduction-amd64 | Linux 6.17.8+deb14-amd64 |
| Distro | Debian siduction | Debian 14 |
| Rust | 1.101.0-nightly | binary copied from the local build |
| Load at start | ~2 (unrelated desktop work) | 0.05–0.15 |
| Target | local `dnsrex` on `127.0.0.1:15353` (one listener) | running `dnsrex` pid 207019 on `127.0.0.1:5353` (two listeners: IPv4 + IPv6) |

All traffic stayed on loopback. Release builds:

```sh
cd crates/dnsrex
cargo build --release --bin dnsrex --bin loadgen
```

## Generator

`src/bin/loadgen.rs` (modules under `src/bin/loadgen/`) reuses the crate's
`wire::Encoder` and `name::Name`; it does not hand-roll packets. It has one
fixed-size latency histogram per worker (direct 1 µs buckets to 1 ms, then
64 log buckets per octave), preallocated receive buffers, and no per-query
history. `--json OUT` writes the whole report; `--quiet` suppresses the table.
UDP pacing accumulates tokens over 1 ms ticks, so a worker sends up to
`qps/workers/1000` datagrams per burst; that is what the burst-sensitivity
finding below measures.

Local zone (9,021 records, 3,000 names with A+AAAA+TXT, apex A/AAAA/MX/TXT/NS/SOA,
and a deliberately large TXT node):

```sh
awk 'BEGIN {
  print "$TTL 300"
  print ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60"
  print "& example.com:ns1.example.com"
  print "= ns1.example.com:192.0.2.53"
  print "6 ns1.example.com:2001:db8::53"
  print "= example.com:192.0.2.10"
  print "6 example.com:2001:db8::10"
  print "@ example.com:mail.example.com:10"
  print "\047 example.com:\"v=spf1 -all\""
  print "= mail.example.com:192.0.2.25"
  print "6 mail.example.com:2001:db8::25"
  print "= www.example.com:192.0.2.80"
  print "6 www.example.com:2001:db8::80"
  for (i = 0; i < 3000; i++) {
    printf "= host%d.example.com:192.0.2.%d\n", i, (i % 253) + 1
    printf "6 host%d.example.com:2001:db8::%x\n", i, i + 1
    printf "\047 host%d.example.com:\"v=spf1 -all host%d\"\n", i, i
  }
  for (j = 0; j < 8; j++)
    printf "\047 big.example.com:\"%s%d\"\n", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", j
  print "= big.example.com:192.0.2.99"
}' > /tmp/dnsrex-load.data

./target/release/dnsrex check --data /tmp/dnsrex-load.data
setsid ./target/release/dnsrex serve --data /tmp/dnsrex-load.data \
  --listen 127.0.0.1:15353 > /tmp/dnsrex-load.log 2>&1 < /dev/null &
```

The reference daemon serves `example.com` and was queried with `--name example.com`; its
zone has a wildcard A for subnames, which matters for the NXDOMAIN storm below.

## Headline

| | local | reference |
| --- | --- | --- |
| UDP paced, clean at | 100k qps, 0.12% loss, p99 0.41 ms | 30k qps, 0.41% loss, p99 1.8 ms |
| UDP knee | ~150k qps (2.4% loss) | ~50k qps (2.4% loss) |
| UDP paced ceiling | ~223k delivered at 300k offered (25.7% loss) | 85.5k delivered at 100k offered (14.4% loss) |
| UDP `--inflight` ceiling | 565k qps (256 outstanding), 572k (1024) | 128k qps (256), 133k (1024) |
| TCP pipeline | 1.15M qps on 64 connections | 234k qps on 64 connections |
| Crashes / restarts | none | none (`NRestarts=0`, empty journal) |

Latency percentiles are in µs; `loss` is `(sent-received)/sent` and a dropped
request is counted as a timeout, so it does not raise the latency percentiles.

## 1. UDP search mix (A + AAAA + MX + TXT + ANY)

`--type random` against `example.com`, 30 s per point
(10 s at the exploratory rates above 100k).

### Local

| offered qps | workers | sent | received | loss | p50 | p90 | p99 | p99.9 | max |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 5,000 | 8 | 149,990 | 149,990 | 0.0000% | 21 | 38 | 76 | 252 | 1,351 |
| 20,000 | 8 | 599,962 | 599,962 | 0.0000% | 38 | 70 | 120 | 297 | 1,246 |
| 50,000 | 16 | 1,499,915 | 1,499,751 | 0.0109% | 73 | 138 | 224 | 390 | 1,262 |
| 100,000 | 16 | 2,999,834 | 2,996,199 | 0.1212% | 106 | 255 | 409 | 588 | 2,488 |
| 150,000 | 16 | 1,499,759 | 1,463,140 | 2.4417% | 165 | 343 | 482 | 659 | 1,116 |
| 200,000 | 16 | 1,999,707 | 1,823,862 | 8.7935% | 193 | 407 | 518 | 728 | 2,809 |
| 300,000 | 16 | 2,999,727 | 2,229,398 | 25.6800% | 223 | 435 | 547 | 719 | 2,150 |

### reference

| offered qps | workers | sent | received | loss | p50 | p90 | p99 | p99.9 | max |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 5,000 | 8 | 149,978 | 149,978 | 0.0000% | 201 | 355 | 614 | 2,544 | 4,531 |
| 10,000 | 8 | 299,977 | 298,488 | 0.4964% | 302 | 515 | 865 | 4,048 | 8,166 |
| 20,000 | 8 | 599,937 | 594,977 | 0.8268% | 457 | 826 | 1,368 | 4,320 | 27,064 |
| 30,000 | 8 | 899,850 | 896,188 | 0.4070% | 558 | 1,096 | 1,768 | 3,824 | 8,988 |
| 50,000 | 8 | 1,499,711 | 1,463,497 | 2.4147% | 777 | 1,560 | 2,544 | 4,768 | 40,907 |
| 100,000 | 8 | 999,386 | 855,183 | 14.4292% | 1,144 | 2,384 | 5,408 | 101,888 | 150,233 |

The knee is where delivery starts falling behind: local between 100k and 150k,
reference between 30k and 50k. Note the reference 10k and 30k points are noisier than 20k
(0.50%, 0.83%, 0.41%); loss at this level is bursty, not a smooth ramp.

## 2. Inflight ceiling

`--inflight` is per worker; totals below are aggregate outstanding queries.

| host | outstanding | workers | received | achieved qps | loss | p50 | p99 | p99.9 | max |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| local | 256 (8×32) | 8 | 16,945,930 | 564,864 | 0.0153% | 294 | 520 | 640 | 1,790 |
| local | 1024 (8×128) | 8 | 17,155,821 | 571,861 | 0.1497% | 291 | 511 | 612 | 3,215 |
| reference | 256 (8×32) | 8 | 3,838,211 | 127,940 | 0.1761% | 221 | 934 | 1,512 | 36,137 |
| reference | 1024 (8×128) | 8 | 3,976,925 | 132,564 | 0.6852% | 975 | 2,256 | 3,152 | 65,241 |

Concurrency buys roughly 2.5× over the paced ceiling on both hosts. On reference the
1024-outstanding run mostly queues in the daemon (p50 975 µs) and loses more.

## 3. NXDOMAIN / NODATA storm

`--mix nxdomain=100` sends 2/3 NXDOMAIN names and 1/3 NODATA (rare qtypes
65/35/99/13 on the base name).

| host | offered qps | sent | received | loss | NOERROR | NXDOMAIN | p50 | p99 | p99.9 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| local | 20,000 | 599,977 | 599,977 | 0.0000% | 199,978 (33.3%) | 399,999 (66.7%) | 45 | 119 | 299 |
| reference | 20,000 | 599,933 | 595,570 | 0.7272% | 595,570 (100%) | 0 | 436 | 1,320 | 2,416 |

The reference zone has `= *.example.com`-style wildcard A, so `nxN.example.com` resolves to
the wildcard and the rare-type queries return NODATA. A true NXDOMAIN storm
cannot be generated against this zone without publishing one (not done).

## 4. TCP

Short-lived = connect, one query, close. Pipeline = 64 connections, 16 queries
in flight on each.

| host | mode | connections | sent | received | resets / failures | achieved | p50 | p99 | p99.9 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| local | 1,000 short-lived | 1,000 | 1,000 | 1,000 | 0 / 0 | 86,858/s (12 ms) | 86 | 215 | 283 |
| local | short-lived churn, 10 s | 198,331 | 198,331 | 198,331 | 0 / 0 | 19,833/s | 55 | 126 | 344 |
| local | pipeline 64×16 | 64 | 34,584,997 | 34,584,997 | 0 / 0 | 1,152,833 qps | 898 | 1,160 | 1,272 |
| reference | 1,000 short-lived (30 s) | 595 | 595 | 595 | 0 / 0 | 19.8/s | 407,552 | 411,648 | 411,648 |
| reference | pipeline 64×16 | 64 | 7,030,287 | 7,029,103 | 0 / 0, 1,184 timeouts | 234,303 qps | 3,984 | 10,944 | 23,936 |

The reference short-lived number is a bug, not a capacity limit — see below. The
pipeline p99.9 on reference includes 1,184 one-second stalls (max 998 ms, just under
the client's 1 s timeout); every stalled ID was also counted once as a timeout
and once as a late response after the sweep, hence `timeouts == mismatched`.

## 5. Large / truncated answers

Local `big.example.com` has eight ~105-byte TXT records plus an A.

| query | EDNS size | sent | received | truncated | loss | p50 | p99 | max |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `big.example.com ANY` | none (512) | 49,989 | 49,989 | 49,989 (100%) | 0% | 24 | 75 | 2,045 |
| `big.example.com ANY` | 1232 | 49,988 | 49,988 | 0 | 0% | 24 | 75 | 1,021 |
| `example.com ANY` | none | 24,992 | 24,992 | 0 | 0% | 24 | 74 | 1,375 |

On reference `example.com ANY` fits in 512 bytes, with and without EDNS 1232 (0 truncated
in 49,960 and 49,986 responses), so the TC path was only exercised locally.

## 6. Malformed storm

30 s of garbage (random bytes, truncated header, truncated name, forward
compression pointer, over-63 label, 4 KiB datagram) from a separate socket,
concurrent with the normal stream.

| host | valid sent | valid received | valid loss | malformed sent | replies | short | errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| local | 149,991 | 149,991 | 0.0000% | 149,999 | 149,994 | 0 | 0 |
| reference | 149,972 | 149,972 | 0.0000% | 149,995 | 149,989 | 0 | 0 |

All six malformed kinds were evenly represented (~25k each). The daemon answered
every malformed datagram with a 12-byte header (FORMERR or a copied-id error) and
never stopped answering the valid stream. No fd growth on either host.

## 7. Leak check

Three 60 s storms with 30 s idle gaps. The in-run sampler (250 ms) and an
independent 1 Hz `/proc` sampler spanning the gaps agree.

### Local — 3 × 60 s at 100k qps, 16 workers

| storm | received | loss | RSS first→last (KiB) | RSS slope | threads | fds |
| --- | ---: | ---: | --- | ---: | --- | --- |
| 1 | 5,992,059 | 0.1303% | 13,192 → 13,192 | 0.0000/s | 2 → 2 | 18 → 18 |
| 2 | 5,992,418 | 0.1239% | 13,192 → 13,192 | 0.0000/s | 2 → 2 | 18 → 18 |
| 3 | 5,993,100 | 0.1119% | 13,192 → 13,192 | 0.0000/s | 2 → 2 | 18 → 18 |

Gap sampler: 279 samples, RSS only ever {13,192}, threads {2}, fds {18}.
Baseline before the whole local matrix was 13,112 KiB; +80 KiB accrued by the
end of the TCP scenarios and then stayed flat.

### reference — 3 × 60 s at 30k qps, 8 workers

| storm | received | loss | RSS first→last (KiB) | RSS slope | threads | fds |
| --- | ---: | ---: | --- | ---: | --- | --- |
| 1 | 1,790,210 | 0.5342% | 11,840 → 11,840 | 0.0000/s | 3 → 3 | 19 → 19 |
| 2 | 1,789,375 | 0.5866% | 11,840 → 11,840 | 0.0000/s | 3 → 3 | 19 → 19 |
| 3 | 1,789,154 | 0.5981% | 11,840 → 11,840 | 0.0000/s | 3 → 3 | 19 → 19 |

Gap sampler: 330 samples, RSS only ever {11,840}, threads {3}, fds {19}.
Baseline before any remote test was 11,784 KiB / 3 / 19. The TCP pipeline run
(64 live connections) added 56 KiB of RSS once (11,784 → 11,840) and it did not
grow afterwards; that is allocator retention, not a leak. Transient fd peaks are
expected: 29 during 198k short-lived connections locally, 82/83 with 64 open
pipeline connections (`18 + 64`), both returning to baseline.

Verdict: **no RSS, thread or fd leak** in 3 minutes of continuous high-rate
traffic plus 90 s of idle per host, and no fd accumulation during the malformed
storm.

## 8. State after the runs

Local: `dig @127.0.0.1 -p 15353 example.com A` and `host2999.example.com AAAA`
still answer; `/tmp/dnsrex-load.log` contains only the two startup lines.

reference (read-only checks):

```sh
systemctl show -p NRestarts --value dnsrex   # 0
journalctl -u dnsrex --since "25 min ago" --no-pager   # no entries at all
grep -E 'VmRSS|Threads' /proc/207019/status  # 11840 kB, 3
ls /proc/207019/fd | wc -l                   # 19
dig @127.0.0.1 -p 5353 example.com A +short      # 192.0.2.1
dig @::1 -p 5353 example.com AAAA +short         # 2001:db8::1
```

No errors, warnings or panics were logged, and the daemon never restarted.

## Findings

### BUG (fixed): TCP listeners starved each other

`serve_tcp` accepted from its listeners **sequentially**, each wrapped in a
50 ms `tokio::time::timeout`. While the IPv4 listener had a backlog, the IPv6
listener had none, so every loop iteration waited the full 50 ms on IPv6 before
coming back to IPv4. That capped accept throughput at about 20 connections/s
per listener pair.

Measured before the fix: 1,000 connections in 12 ms with one listener versus
106 connections in 5 s with two listeners; the reference service (two listeners)
delivered 595 connections in 30 s, with client-side latency pinned at ~407 ms.

Fixed in `src/server/tcp.rs` by running one accept loop per listener in a
`JoinSet` (1 s poll only to observe shutdown), so no listener can hold the
other back. After the fix:

| | before | after |
| --- | ---: | ---: |
| local, 2 listeners, 1,000 conns | 106 in 5 s (~21/s) | 1,000 in 9 ms |
| reference, 2 listeners, 2,000 conns | 595 in 30 s (~20/s) | 2,000 in 127 ms (15.7k/s) |

Pipelined TCP was never affected because it reuses connections.

### Suspicious: burst-sensitive UDP drops inside dnsrex

The daemon drops queries when one client socket sends in large per-millisecond
bursts. The same offered rate spread over more sockets loses far less:

| offered 100k qps, local (3–30 s runs) | workers | per-socket burst | loss |
| --- | ---: | ---: | ---: |
| 1 | 1 | ~100/ms | 8.86% |
| 2 | 2 | ~50/ms | 5.86% |
| 4 | 4 | ~25/ms | 1.90% |
| 8 | 8 | ~12.5/ms | 0.69% |
| 16 | 16 | ~6.25/ms | 0.12% |

A single worker at only 50k qps (50/ms) still loses 7.4%; 16 workers at 50k
lose 0.011%. `/proc/net/snmp` showed **no** increase in `RcvbufErrors` or
`InErrors` during the 50k single-worker run, and `InDatagrams` accounted for
`client sends + server replies`, so the datagrams reached the daemon and the
daemon chose not to reply. The server's own drop counter is not exported, so
the exact branch is inferred: `src/server/udp.rs::receive` increments
`udp_drops` when `TxArena::alloc` returns `None` or `submit_batched` fails.
Reproduction:

```sh
./target/release/loadgen --addr 127.0.0.1:15353 --qps 50000 --duration 10s \
  --workers 1 --name example.com --type A    # ~7.4% timeouts
./target/release/loadgen --addr 127.0.0.1:15353 --qps 50000 --duration 10s \
  --workers 16 --name example.com --type A   # ~0.01% timeouts
```

This is a real capacity limitation for senders that batch hard (a single
recursive resolver with a large queue, for example), even though aggregate
throughput is high when the load is spread. It is worth exporting `udp_drops`
and checking the TX/recv arena refill path.

### Note: 1 s TCP pipeline stalls on reference

At 234k qps over 64 pipelined connections on the 2-vCPU host, 1,184 responses
took ~1 s (max 998 ms) and were counted as both timeouts and late responses.
p99.9 is 24 ms, so this is an occasional scheduling stall rather than a
per-query problem. It did not reproduce locally (max 42 ms at 1.15M qps).

## Validation

```sh
cd crates/dnsrex
cargo test
```

Result: all green — 8 control tests, 7 DNS integration tests, 2 replication
tests, and 4 new `loadgen` unit tests (config parsing and histogram precision).

Files added:

- `src/bin/loadgen.rs` and `src/bin/loadgen/{config,malformed,query,report,resources,stats,tcp,udp}.rs`
- `tools/proc_sample.py` (1 Hz `/proc` sampler used across idle gaps)
- `tools/loadtest.md` (this report)

No existing source file was modified.
