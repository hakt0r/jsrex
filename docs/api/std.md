# `rt:std` — the headline surface

The import a normal app uses. It re-exports the live surface of every track, so
one specifier covers servers, files, signals, processes, cells, workers and
deploy.

```js
import {
  serve, router, fetch, Response, Headers, file,
  signal, computed, effect, batch,
  readFile, writeFile, readDir, fileSignal, envSignal,
  timeSignal, procSignal, onSignal, metrics, args,
  Command, sh, join, waitGroup, semaphore, scope,
  Worker, parentPort, cells, Cell,
  deployServe, packBundle, dlopen,
} from 'rt:std'
```

`rt:std` does **not** export `rt:ui` — `html`, `render` and `mount` come from
`rt:ui`.

## What it re-exports

| From | Names |
| --- | --- |
| [`rt:signals`](./signals.md) | `signal`, `computed`, `effect`, `batch` |
| [`rt:net`](./net.md) | `serve`, `fetch`, `Request`, `Response`, `Headers`, `file`, `ServerSentEvent`, `EventSource`, `sse`, `WebSocket`, `upgrade`, `ServerWebSocket`, `UdpSocket`, `udp`, `UnixSocket`, `unix`, `router`, `proxy`, `adoptSocket`, `adoptRequests` |
| [`rt:http`](./http.md) | `serve`, `fetch`, `sse`, `tunnel` (the TLS-aware versions win) |
| [`rt:io`](./io.md) | `readFile`, `writeFile`, `appendFile`, `stat`, `readDir`, `mkdir`, `chmod`, `rename`, `remove`, `env`, `fileSignal`, `envSignal` |
| `config.js` | `loadConfig`, `configValue`, `appSection`, `configDir`, `configFile`, `stateDir` |
| [`rt:os`](./os.md) | `timeSignal`, `procSignal`, `onSignal`, `metrics`, `args`, `unwatch`, `SIG` |
| [`rt:process`](./process.md) | `Command`, `ChildProcess`, `sh`, `SIGNALS`, `signalName`, `signalNumber` |
| [`rt:async`](./async.md) | `join`, `waitGroup`, `semaphore`, `scope`, `Scope` |
| [`rt:workers`](./workers.md) | `Worker`, `parentPort`, `RUNNING`, `TERMINATED`, `shareBuffer`, `openSharedBuffer`, `isWorker` |
| [`rt:cells`](./cells.md) | `cells`, `Cell` |
| [`rt:apps`](./apps.md) | `openApps`, `openObjects`, `runApp`, `staticHandler`, `assetHandler`, `cgiHandler`, `fastCgiHandler` |
| [`rt:deploy`](./deploy.md) | `deploy`, `deployServe`, `packBundle`, `parseBundle`, auth helpers, probes |
| [`rt:ffi`](./ffi.md) | `dlopen`, `pointer`, `isPointer`, `parseSignature`, `formatSignature` |

## Example

```js
import { serve, signal, computed, Response } from 'rt:std'

const hits = signal(0)
const body = computed(() => `hits: ${hits.value}\n`)

serve({ port: 3000 }, () => {
  hits.value += 1
  return new Response(body.value, { headers: { 'content-type': 'text/plain' } })
})
```

## Notes

- Only one `serve` is exported: it is the `rt:http` version, which delegates to
  `rt:net` for plaintext and to the TLS path for `https:`/`tls`.
- `rt:std` has no side effects beyond the module graph; importing it does not
  bind a listener or start a timer.
- Everything stateful here is scoped: signals created inside
  [`scope()`](./async.md#scope) are disposed when the scope ends.
