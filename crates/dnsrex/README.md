# dnsrex

A lean authoritative DNS server in the tinydns tradition, with `rt-cells`
replication built in.

- Authoritative only. No recursion, no cache, no resolver.
- UDP and TCP, IPv4 and IPv6.
- Static data file, compiled to an immutable in-memory index.
- No DNSSEC, no AXFR/IXFR, no dynamic updates.
- One `rt-cells` cell is the source of truth; the primary pushes committed
  segments to replicas.

The DNS data plane is `rt-ring` (io_uring, Linux 6.x+), the control plane is a
separate thread running the cell watcher, the push loop and the small framed TCP
receiver. There is no HTTP server in the daemon.

## Build and test

```sh
cd crates/dnsrex
cargo test
cargo build --release
```

The crate is standalone and is deliberately **not** a member of the jsrex
workspace. It lives inside the repository because that is where the reused
crates are; it has its own `[workspace]` and depends on `rt-ring` and `rt-cells`
by path. Build it from this directory.

## Data file

The format is deliberately tinydns-shaped, with IPv6 as a first-class record.
Names are fully qualified (a trailing dot is optional). `$TTL` sets the default
for subsequent records.

```text
$TTL 300

# SOA: .apex:primary:hostmaster:serial:refresh:retry:expire:minimum
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60

# NS: &owner:target
& example.com:ns1.example.com

# A: =owner:ip
= ns1.example.com:192.0.2.53

# AAAA: 6owner:ip6
6 ns1.example.com:2001:db8::53

# A + automatic IPv4 PTR: +owner:ip
+ web.example.com:192.0.2.81

# CNAME: Cowner:target
C alias.example.com:www.example.com

# MX: @owner:target:preference
@ example.com:mail.example.com:10

# TXT: 'owner:text
' example.com:"v=spf1 -all"

# PTR: ^owner:target
^ 81.2.0.192.in-addr.arpa:web.example.com

# SRV: Sowner:target:port:priority:weight
S _https._tcp.example.com:www.example.com:443:0:5
```

`+` generates the forward A record and a PTR under `in-addr.arpa`. The PTR is
soft: it is skipped if the file has no reverse zone covering that name.

Every record may carry its own trailing TTL. With the exact field count above
the ambient `$TTL` applies; one extra trailing field overrides it. SOA takes no
TTL field.

```text
& example.com:ns1.example.com:43200
= www.example.com:192.0.2.80:600
@ example.com:mail.example.com:10:800
' example.com:"v=spf1 -all":900
```

An IPv6 value may be written as text (`2001:db8::53`) or in the legacy tinydns
form: 32 hex characters without colons
(`20010db8000000000000000000000053`). Kind `3` is the legacy AAAA marker and
carries the same payload. A colon-form address wins over a trailing TTL, so use
the hex form when a TTL must be unambiguous.

TXT values decode tinydns octal escapes: `\DDD` (exactly three octal digits)
becomes that byte, and `\\` becomes a backslash. A literal `:` is not allowed in
a TXT value; write `\072`.

```text
' example.com:"v=DMARC1;\040p=quarantine;mailto\072spam@example.com"
```

Wildcards use a `*` owner label:

```text
= *.example.com:192.0.2.9
C *.alias.example.com:www.example.com
```

A wildcard answers only when no exact node exists and the queried name is not an
empty non-terminal. The closest ancestor's `*` node wins, and the answer is
presented under the queried name (answer section only). CNAME chains from a
wildcard are still followed in-zone.

Validate a file without serving it:

```sh
dnsrex check --data example.data
```

## Static serving

```sh
dnsrex serve --data example.data --listen 127.0.0.1:5353
```

Defaults are `127.0.0.1:5353` and `[::1]:5353`, TCP enabled. Use
`--listen 0.0.0.0:53 --listen [::]:53` for a real listener. Port 53 needs the
usual capability or a socket-activation wrapper.

```sh
dig @127.0.0.1 -p 5353 www.example.com A
dig @127.0.0.1 -p 5353 www.example.com AAAA
dig @127.0.0.1 -p 5353 www.example.com A +tcp
dig @::1 -p 5353 www.example.com A
```

## Replication

One cell holds the whole dataset:

```text
CellId { class: "dns", id: "<cluster>" }
key: "zones"
value: "DNSREX1\n" + the data file above
```

The primary server is the only process allowed to mutate the cell. It watches
the cell, rebuilds the immutable `Db` on a commit, and pushes the committed
`JSEXSEG` / `JSEXSNAP` bytes to every `--push-to` peer.

Primary:

```sh
dnsrex serve \
  --state /var/lib/dnsrex --cell dns/prod \
  --accept 10.0.0.1:8053 \
  --push-to 10.0.0.2:8053 \
  --push-to 10.0.0.3:8053 \
  --token-file /etc/dnsrex/replicate.token \
  --listen 0.0.0.0:53 --listen [::]:53
```

Replica:

```sh
dnsrex serve \
  --state /var/lib/dnsrex --cell dns/prod \
  --accept 10.0.0.2:8053 \
  --token-file /etc/dnsrex/replicate.token \
  --listen 0.0.0.0:53 --listen [::]:53
```

Publish a new dataset to the primary:

```sh
dnsrex publish \
  --server 10.0.0.1:8053 \
  --token-file /etc/dnsrex/replicate.token \
  --data example.data
```

Query a node's replication state:

```sh
dnsrex status \
  --server 10.0.0.1:8053 \
  --token-file /etc/dnsrex/replicate.token
```

`publish --state ...` writes a cold, local cell (useful for tests or for a node
that has not started serving yet). It cannot update a cell already open in a
running server; use `--server` for live publication.

## Control protocol

`--accept` opens a TCP listener carrying a tiny framed binary protocol. Peers
are written as `host:port` (`http://host:port` is still accepted and stripped for
compatibility; paths are not). Every connection is one request:

1. The client sends `HELLO` with the shared token.
2. The client sends exactly one request frame.
3. The server replies with exactly one frame and closes.

Frame header (12 bytes, then the payload):

```text
magic[4] = "DNSX"
version  = 1        u8
kind            u8
flags           u16  little-endian, currently 0
length          u32  little-endian, payload bytes
payload[length]
```

Payloads are capped at 128 MiB. Oversized, truncated, bad-magic and
unknown-kind frames are rejected; the server never panics on malformed input.

| Kind | Name       | Payload                                                |
| ---- | ---------- | ------------------------------------------------------ |
| 1    | `HELLO`    | opaque token bytes (UTF-8)                             |
| 2    | `STATUS_REQ` | empty                                                |
| 3    | `STATUS_REP` | `seq u64 \| cv u64 \| serving_seq u64`               |
| 4    | `SEGMENT`  | `JSEXSEG` bytes                                        |
| 5    | `SNAPSHOT` | `JSEXSNAP` bytes                                       |
| 6    | `PUBLISH`  | `if_seq u64 \| owner_len u16 \| owner UTF-8 \| data UTF-8` |
| 7    | `ACK`      | `seq u64 \| cv u64 \| applied u64 \| epoch u64`       |
| 8    | `ERROR`    | `code u16 \| UTF-8 message`                            |
| 9    | `ZONE_REQ` | empty                                                  |
| 10   | `ZONE_REP` | `seq u64 \| cv u64 \| len u32 \| text UTF-8`           |

`PUBLISH` carries the raw dnsrex data file (without the `DNSREX1` cell header);
the server validates it with `zone::parse` and commits it under a lease. `if_seq`
is an optimistic-concurrency guard: when non-zero and different from the cell's
current `seq`, the server replies with `ERROR` code `7` (`CONFLICT`) and
`conflict current_seq=<N>`. Validation failures use code `8` (`INVALID`) and a
`line N: message` text. A `SEGMENT` or `SNAPSHOT` is applied to the local cell and
acknowledged with the resulting `seq`/`cv`/`epoch`. `ZONE_REQ` returns the raw
data text stored in the cell (the `DNSREX1` header stripped, empty when no value
is stored) with the current `seq`/`cv`. `serving_seq` is the cell sequence of the
last zone revision compiled into the serving database; compare `seq` across
nodes to measure replication lag.

`dnsrex status` and `dnsrex zone --json` print machine-readable state for an
admin panel, and `--json` is available on every command that emits a result:

```sh
dnsrex status --server 10.0.0.1:8053 --token-file token --json
{"ok":true,"seq":12,"cv":9,"serving_seq":11}

dnsrex zone --server 10.0.0.1:8053 --token-file token --json
{"ok":true,"seq":12,"cv":9,"text":". example.com:...\n"}

dnsrex publish --server 10.0.0.1:8053 --token-file token \
  --data example.data --if-seq 12 --json
{"ok":true,"seq":14,"cv":11,"epoch":3}

dnsrex check --data example.data --json
{"ok":true,"zones":[{"apex":"example.com","serial":2,"records":12,"entries":[{"name":"example.com","type":"A","ttl":43200,"value":"192.0.2.1"}]}]}
```

`entries` lists every stored `RR` for the zone (apex SOA and NS included),
sorted by name, type and value. `type` is the uppercase mnemonic and `value`
is its presentation form: an address, a target name, `"<preference>
<exchange>"` for MX, `"<priority> <weight> <port> <target>"` for SRV,
`"<mname> <rname> <serial> <refresh> <retry> <expire> <minimum>"` for SOA, and
the decoded text for TXT. `serial` is the SOA serial (0 when absent);
`records` is the RR count.

JSON failures are self-describing:

```json
{"ok":false,"code":"conflict","message":"current seq 15","current_seq":15}
{"ok":false,"code":"invalid","line":4,"message":"invalid IPv4 address"}
{"ok":false,"code":"control","message":"peer error 1: invalid token"}
```

`check` validation failures omit the code: `{"ok":false,"line":N,"message":"..."}`.
Exit codes are `0` success, `2` control/peer failure, `3` validation failure and
`4` conflict. Without `--json`, the human output is unchanged.

Pushes are acknowledged only after the segment is durable in the peer's cell.
The cell log itself is the outbox. On a commit the primary asks each peer for its
`seq`, sends a `SEGMENT` (or a `SNAPSHOT` when the peer fell below the log floor
or reported a gap), and advances its cursor only after the `ACK`. A failed push
retries with backoff; an `ERROR` reply forces a snapshot. There is one writer,
fenced by the cell lease and epoch. No quorum, no leader election, no automatic
peer discovery.

A replica already has the full cell log, so it can be promoted manually by
starting it with `--accept` + `--push-to` after the old primary stops. The lease
epoch fences stale writers.

## Migration and ACME

`tools/tinydns_port.js` converts a live tinydns `data` file into the dnsrex
format: it takes the zone set from the NS owners, synthesizes one SOA per apex,
rewrites `.` NS records to `&`, keeps per-record TTLs, and passes the 32-hex
AAAA form through. Exclude zones you are not authoritative for:

```sh
deno run --allow-read tools/tinydns_port.js /etc/tinydns/root/data \
  --exclude=example.net > ported.data
dnsrex check --data ported.data --json
```

The gateway's DNS-01 provider (`apps/gateway/dns/provider.js`) uses the
control API directly: read the cell, follow an existing `_acme-challenge` CNAME,
insert or remove one TXT record, publish with `--if-seq` (retrying on conflict),
and wait for the replicas to report the new `serving_seq`. There is no
certbot or Python hook in that path.

Environment: `DNSREX_SERVER` (default `127.0.0.1:8053`), `DNSREX_TOKEN_FILE`,
`DNSREX_REPLICAS` (comma-separated control addresses) or `DNSREX_REPLICAS_FILE`
(the HTTPS replica list), `DNSREX_ACME_TTL` (default 60) and
`DNSREX_ACME_WAIT` seconds.

The daemon owns `:53` on both authoritative hosts (`0.0.0.0:53` and
`[::]:53`, UDP and TCP). `tinydns.service`, `axfrdns.socket` and
`jsrex-dns-sync.service` are disabled; the pre-cutover data lives in
`/root/dnsrex-cutover/` on each host for rollback. The old and new servers were
compared record-by-record with `tools/preflight_compare.py` before the switch.

## Wire behaviour

- One question, `IN` class, `QUERY` opcode. Anything else gets `FORMERR`,
  `NOTIMP`, or `REFUSED`.
- `AA=1` for authoritative answers, `RA=0` always, `RD` copied.
- `NXDOMAIN` / `NODATA` carry the zone SOA with the negative TTL.
- CNAME chains are followed in-zone (bounded).
- Delegations return a referral with in-bailiwick glue.
- `ANY` returns the node's records (tinydns-style), capped by the response size.
- Wildcards are expanded per the data-file rules: exact match first, empty
  non-terminals suppress them, the closest ancestor's `*` wins, and the owner
  is rewritten to the queried name in the answer section.
- EDNS(0) is accepted; version > 0 gets `BADVERS`.
- UDP responses cap at the client's advertised size, at most 1232 bytes, and
  set `TC` when records are dropped. TCP responses are not truncated.
- `AXFR`, `IXFR`, `NOTIFY`, DNSSEC, ECS, cookies and padding are not implemented.

## Not in v1

- DNSSEC signing/validation.
- Zone transfers and NOTIFY.
- Recursion or forwarding.
- BIND zone-file syntax.
- Automatic IPv6 reverse (`ip6.arpa`) synthesis.
- TLS on the control listener. The protocol is a pre-shared token over plain
  TCP; keep it on a private network, or front it with the jsrex gateway.
- Prometheus metrics. The `status` command exposes `seq`/`cv`/`serving_seq`; the
  process counts UDP/TCP/query/apply events internally.
