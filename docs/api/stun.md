# `rt:stun` — STUN and TURN

RFC 5389/8489 STUN (client and server) plus RFC 5766/8656 UDP TURN, all over the
ring.

```js
import { stun, turn, StunServer, TurnAllocation, TurnChannel, TurnServer } from 'rt:stun'
```

## STUN

### `stun.bind(options)`

Exchange a binding request and resolve with the reflexive address.

```js
const { mapped, responseOrigin, otherAddress, software } =
  await stun.bind({ server: 'stun.example:3478' })

console.log(mapped)   // '203.0.113.7:41234'
```

| Option | Meaning |
| --- | --- |
| `server` | `host:port` (required) |
| `username`, `password` | Long-term credentials |
| `timeout` | Milliseconds |
| `fingerprint` | Include the FINGERPRINT attribute |

### `stun.serve(options)`

Bind a STUN server. Requests are answered natively; the runtime keeps the
server's loop.

```js
const server = await stun.serve({ port: 3478 })
// server.port, server.close()
```

Options: `host`, `port` (default `3478`), `realm`, `users` (`[{ username,
password }]`), `username`, `password`, `software`, `fingerprint`.

## TURN

### `turn.allocate(options)`

```js
const allocation = await turn.allocate({
  server: 'turn.example:3478',
  username,
  password,
})

allocation.relayed    // relayed transport address
allocation.mapped     // client reflexive address
allocation.lifetime   // seconds
```

### `TurnAllocation`

| Member | Meaning |
| --- | --- |
| `.refresh(lifetime = 600)` | Extend the allocation |
| `.createPermission(peer)` | Allow traffic to `peer` |
| `.channel(peer)` | Bind a channel → `TurnChannel` |
| `.send(peer, data)` | Send a datagram (creates a permission on demand) |
| `.recv()` | Await one datagram → `{ data, from }`, or `null` when closed |
| `.close()` | Deallocate the relay |

### `TurnChannel`

```js
const channel = await allocation.channel('198.51.100.9:5000')

await channel.send('hello')

for await (const { data, from } of channel) console.log(from, data)
```

`TurnChannel` has `send`, `recv` and an async iterator.

### `turn.serve(options)`

Bind a TURN server with long-term credentials.

```js
const server = await turn.serve({
  port: 3478,
  realm: 'example.com',
  users: [{ username: 'alice', password: 'secret' }],
})
```

The module also exports `serveTurn` — the same function outside the `turn`
namespace.

Options: `host`, `port`, `realm`, `users`, `relayIp`, `lifetime`, `software`,
`fingerprint`.

## Notes

- STUN is one-shot (a promise); a TURN allocation's data is an async iterator.
  There is no `EventEmitter`.
- TCP/TLS TURN relay is out of scope; the implementation is UDP.
- `rt:turn` is the TURN-only specifier pinned to this implementation:
  [`rt:turn`](./turn.md).
