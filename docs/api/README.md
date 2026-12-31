# jsrex API reference

The built-in modules are pure ESM and shipped inside the binary. There is no
install step, no version to resolve, and no separate type package.

```js
import { serve, signal, computed } from 'rt:std'
import { readFile, fileSignal } from 'rt:io'
import { cells } from 'rt:cells'
```

Every native call goes through the single bridge `core.op(name, ...args)`. JS
never sees an fd, pointer, or native handle — which is why these APIs look like
small Web APIs rather than a binding layer.

Two rules decide the shape of every module:

1. **If it changes over time, it is a signal.** If it happens once, it is a
   promise. There is no `EventEmitter` and no callback-as-primary-API.
2. **Native sources never wake JS one event at a time.** One completion-queue
   drain per tick becomes one `batch()` and one effect flush.

See [`contracts.md`](../../contracts.md) §3–§4 for the frozen rules.

---

## By group

### Runtime

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:std` | The headline surface: `serve`, `fetch`, I/O, signals, processes, cells, UI helpers | [std](./std.md) |
| `rt:signals` | `signal`, `computed`, `effect`, `batch`, `sharedSignal` | [signals](./signals.md) |
| `rt:io` | Files, directories, environment, `writeFd`, `closeFd`, `fileSignal`, `envSignal` | [io](./io.md) |
| `rt:os` | `timeSignal`, `procSignal`, `onSignal`, `waitFd`, `waitAny`, `kill`, `uid`, `gid`, `metrics`, `args`, `which`, `PATH` | [os](./os.md) |
| `rt:auth` | Linux-PAM authentication and session lifecycle | [auth](./auth.md) |

`rt:config` and `rt:paths` are internal modules, not `rt:` specifiers. Their
functions are re-exported by `rt:std` (`loadConfig`, `configValue`, `appSection`,
`configDir`, `configFile`, `stateDir`); the pages are kept for reference.

| Internal module | What it gives you | Page |
| --- | --- | --- |
| `config.js` | `loadConfig`, `configValue`, `appSection` | [config](./config.md) |
| `paths.js` | `configDir`, `configFile`, `stateDir`, `stateChild` | [paths](./paths.md) |

### Processes and concurrency

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:process` | `Command`, `ChildProcess`, `sh`, `SIGNALS` | [process](./process.md) |
| `rt:async` | `join`, `waitGroup`, `semaphore`, `scope`, `Scope` | [async](./async.md) |
| `rt:workers` | `Worker`, `parentPort`, `shareBuffer`, `openSharedBuffer` | [workers](./workers.md) |
| `rt:bus` | Zero-copy publish/subscribe across runtimes | [bus](./bus.md) |
| `rt:ffi` | `dlopen`, `pointer`, `parseSignature` | [ffi](./ffi.md) |

### Network

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:net` | `serve`, `fetch`, `router`, `WebSocket`, `sse`, `udp`, `unix`, `tcp`, raw stream listeners/datagrams, `proxy`, Web API classes | [net](./net.md) |
| `rt:http` | HTTPS/TLS superset of `serve`/`fetch`, `tunnel`, middleware pipeline | [http](./http.md) |
| `rt:pubsub` | WebSocket query/response and topic fan-out for live apps | [pubsub](./pubsub.md) |
| `rt:quic` | HTTP/3 `serve`, `quicFetch` | [quic](./quic.md) |
| `rt:stun` | STUN client/server, TURN allocation and channels | [stun](./stun.md) |
| `rt:turn` | TURN-only specifier for the `rt:stun` implementation | [turn](./turn.md) |
| `rt:acme` | `acmeCertificate`, `challengeType`, `webrootProvider` | [acme](./acme.md) |

### Data

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:cells` | Durable KV/SQL cells, commits, watchers, leases, snapshots, replication | [cells](./cells.md) |
| `rt:apps` | Deployed app routing, object storage, static/asset/CGI/FastCGI handlers | [apps](./apps.md) |
| `rt:cloud` | The deploy graph: schema, derivation, apply, explain, store | [cloud](./cloud.md) |
| `rt:dns` | Authoritative DNS control, providers, replication | [dns](./dns.md) |
| `rt:secrets` | `createSecrets` and the provider-backed encrypted store | [secrets](./secrets.md) |

### Deploy

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:deploy` | `deploy`, `deployServe`, `packBundle`, auth, placement, probes | [deploy](./deploy.md) |
| `rt:gateway` | `startGateway`: deploy listener + HTTP/3 + plain-HTTP front | [gateway](./gateway.md) |
| `rt:service` | `service`, `run_cli`, systemd units from JS | [service](../guides/service.md) |
| `rt:systemd` | systemd and logind: `notify`, units, sessions, power | [systemd](./systemd.md) |
| `rt:dev` | `createDevServer`, local CA and TLS | [dev](./dev.md) |
| `rt:compile` | Assemble a standalone executable from in-memory files | [compile](./compile.md) |

### Frontend and desktop

| Module | What it gives you | Page |
| --- | --- | --- |
| `rt:ui` | `html`, `render`, `mount`, `webview`, SSR, packaging | [ui](./ui.md) |
| `rt:desktop` | Clipboard, `open`, `notify` | [desktop](./desktop.md) |
| `rt:gpui` | Native GPUI window backend and widget constructors | [gpui](./gpui.md) |
| `rt:gfx` | Native window, 3D renderer, NGF1 frame builder, mesh generators | [gfx](./gfx.md) |
| `rt:x11` | X11 client connection, wire helpers, DRI3 and PRESENT | [x11](./x11.md) |
| `rt:jsx` | In-loader JSX transform for app code | [jsx](./jsx.md) |

### Boot globals (no import)

| Surface | What it gives you | Page |
| --- | --- | --- |
| Web platform (`rt:web`) | `crypto`, `URL`, `Blob`, streams, DOM, storage, locks | [web](./web.md) |
| WebGPU | `navigator.gpu` (desktop) | [gpu](./gpu.md) |
| Web Audio | `AudioContext`, `OfflineAudioContext` (desktop) | [audio](./audio.md) |

### Tooling

| Module | What it gives you | Page |
| --- | --- | --- |
| `test:runner` | `describe`, `test`, `expect`, `mock`, snapshots | [test-runner](../guides/test-runner.md) |
| `rt:repl` | REPL bootstrap and result printer | [repl](./repl.md) |
| `rt:global` | The boot-published globals (`fetch`, `Request`, …) | [global](./global.md) |
| `rt:serve` | The compile binder: bind a compiled entry's exported handler | [serve](./serve.md) |
| `rt:mcp` | MCP server, tool registry, docs resources, wire and result helpers | [mcp](./mcp.md) |

---

## By task

| I need to… | Use |
| --- | --- |
| Handle an HTTP request | [`serve`](./http.md#serve) and [`Response`](./net.md#response) |
| Route by method, path, host or prefix | [`router`](./net.md#router) |
| Stream a response or request body | [`ReadableStream`](./net.md#streaming) and [streaming guide](../guides/streaming.md) |
| Push server events | [`sse`](./net.md#sse) |
| Open a WebSocket | [`WebSocket`](./net.md#websocket) / [`upgrade`](./net.md#websocket) |
| Add live queries and topics to a socket | [`createPubSub`](./pubsub.md#createpubsuboptions) |
| Read a file reactively | [`fileSignal`](./io.md#filesignal) |
| Watch an environment variable | [`envSignal`](./io.md#envsignal) |
| Tick on a timer | [`timeSignal`](./os.md#timesignal) |
| Spawn a process | [`Command`](./process.md#command) |
| Run N tasks and collect results | [`join`](./async.md#join) / [`waitGroup`](./async.md#waitgroup) |
| Cap concurrency | [`semaphore`](./async.md#semaphore) |
| Run code on another thread | [`Worker`](./workers.md#worker) |
| Persist bytes durably | [`cells.open`](./cells.md#cellsopen) |
| Commit a batch of writes | [`Cell.commit`](./cells.md#commit) |
| Watch committed deltas | [`Cell.watch`](./cells.md#watch) |
| Encrypt a secret at rest | [`createSecrets`](./secrets.md) |
| Deploy a bundle | [`deployServe`](./deploy.md#deployserve) |
| Ship a single executable | [`compile`](./compile.md) |
| Build a live UI | [`mount`](./ui.md#mount) / [`render`](./ui.md#render) |
| Call a C library | [`dlopen`](./ffi.md) |

---

## Conventions used in these pages

- **Signatures** show argument names and return shapes, not full TypeScript.
  `→ Promise<T>` means the call is asynchronous.
- **Bytes** means `Uint8Array`. A zero-copy result is a view over an arena;
  call `release()` when you hold it across a tick (see [io](./io.md#zero-copy)).
- **Signals** returned by `rt:io`, `rt:os` and `rt:cells` carry a
  non-enumerable `cellId` and a `dispose()` method, and participate in
  [`scope()`](./async.md#scope) teardown.
- **`options.signal`** is an `AbortSignal` wherever cancellation is supported.

The reference is checked against the source by
`jsrex task docs/check-api`.
