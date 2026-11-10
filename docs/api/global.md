# `rt:global` — boot-published globals

`rt-core` evaluates this module once at boot, before your entry module, so
scripts and the REPL get the Web networking classes and `fetch` without an
import — exactly as a browser or Deno does.

```js
// no import needed
const res = await fetch('https://example.com/')
const ws = new WebSocket('wss://example.com/socket')
```

## Published

| Global | From |
| --- | --- |
| `fetch` | [`rt:http`](./http.md) — an `https:` URL uses TLS |
| `Request`, `Response`, `Headers` | [`rt:net`](./net.md) |
| `WebSocket` | [`rt:net`](./net.md) |
| `EventSource` | [`rt:net`](./net.md) |

The non-module globals (`crypto`, `URL`, `Blob`, `performance`, timers,
`AbortSignal`, streams, …) are installed by the boot fragments and are covered in
[the Web platform page](./web.md).

## Notes

- `fetch` from `rt:std` is the same function; the global is a convenience, not a
  second implementation.
- Importing `rt:global` has no effect on an already-booted runtime; it is a boot
  fragment.
- A module that prefers explicit imports can ignore the globals entirely.
