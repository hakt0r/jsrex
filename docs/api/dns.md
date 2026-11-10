# `rt:dns` — authoritative DNS control

The control plane behind `jsrex cloud`: drive an external `dnsrex` process, use
it as an ACME DNS-01 provider, check propagation, and replicate a zone to
secondary nameservers.

```js
import {
  createControl, createProvider,
  loadReplicas, replicaStatus, replicaZone,
  dnsMismatches, startReplication,
} from 'rt:dns'
```

## `createControl(options)`

A control handle over the `dnsrex` binary.

```js
const control = createControl({
  bin: '/usr/local/bin/dnsrex',
  control: '127.0.0.1:8053',
  tokenFile: '/etc/dnsrex/control.token',
  timeout: 5000,
})

const status = await control.status()
const zone = await control.zone()
await control.publish(zoneText, { ifSeq: status.seq })
await control.check(zoneText)
```

| Member | Meaning |
| --- | --- |
| `status(where?)` | Server status |
| `zone(where?)` | The current zone text and sequence |
| `publish(text, { ifSeq })` | Replace the zone if the sequence still matches |
| `check(text)` | Validate zone text without publishing |

`where`/`ifSeq` select a server when the control endpoint fronts several
replicas. Failures come back as `{ ok: false, code, message }` rather than
throwing.

## `createProvider(control = createControl())`

An ACME DNS-01 provider: `present(entry)` publishes the challenge record and
`cleanup(entry)` removes it.

```js
const provider = createProvider()

await acmeCertificate({
  dir,
  names: ['*.example.com'],
  challenge: 'dns-01',
  ...provider,
})
```

## Replicas

```js
const replicas = await loadReplicas('/etc/jsrex/replicas.json')
// [{ name, url, token? }, …]

await replicaStatus(replica)   // GET /_dns/status
await replicaZone(replica)     // GET /_dns/zone
```

## `startReplication(options)`

Push the primary zone to every replica on an interval.

```js
const replication = startReplication({
  bin: '/usr/local/bin/dnsrex',
  replicas: '/etc/jsrex/replicas.json',
  interval: 1000,
  timeout: 5000,
})

await replication.tick()   // run one pass now
```

A pass is idempotent: a replica already at the current sequence is skipped.

## `dnsMismatches(domains)`

Resolve a list of `{ domain, record, want }` and return human-readable mismatch
strings for anything that has not propagated.

```js
const problems = await dnsMismatches([
  { domain: 'example.com', record: 'AAAA', want: '2001:db8::1' },
])
```

An empty array means everything matches.

## Notes

- DNS writes go through the provider process, not a raw socket. That keeps
  provider quirks out of the runtime.
- Propagation is eventually consistent; use a replica's sequence or
  `dnsMismatches` instead of sleeping.
- The cloud graph derives DNS intent with [`rt:cloud`](./cloud.md); this module
  executes it.
