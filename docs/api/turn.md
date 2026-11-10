# `rt:turn` — TURN-only specifier

A pinned name-set for TURN. The implementation lives in
[`rt:stun`](./stun.md); this module exists so an app that only uses TURN can
import the exact surface and say so.

```js
import { allocate, serve, turn, TurnAllocation, TurnChannel, TurnServer } from 'rt:turn'

const allocation = await allocate({ server, username, password })
const channel = await allocation.channel(peer)
await channel.send('hello')

for await (const { data, from } of channel) console.log(from, data)
```

| Export | Same as |
| --- | --- |
| `allocate` | [`turn.allocate`](./stun.md#turnallocateoptions) |
| `serve` | [`turn.serve`](./stun.md#turnserveoptions) |
| `turn` | the TURN namespace object |
| `TurnAllocation`, `TurnChannel`, `TurnServer` | the classes from `rt:stun` |

See [`rt:stun`](./stun.md) for options, allocation lifetime and channel
semantics.

## Notes

- Importing `rt:turn` also loads the STUN codec; there is no separate build.
- Only UDP TURN is implemented.
