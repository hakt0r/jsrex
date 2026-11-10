# Getting started

jsrex is a JavaScript runtime for Linux servers and desktop tools. It runs plain
ESM, has no package manager and no bundler, and installs its own built-in `rt:`
modules. Everything that keeps happening — files, sockets, processes, clocks —
is a signal; promises are for things that happen once.

> 0.1 is a real runtime, not a scaffold, but it is pre-1.0. `contracts.md` is
> the frozen contract; compatibility is not promised from one release to the
> next. Read [status and limits](../README.md#status-and-limits) before betting a product
> on it.

## Build it

The toolchain is pinned in `rust-toolchain.toml` (a nightly — V8 needs one).
The engine (`deno_core` + V8) is behind the `engine` feature; `rt-cli` defaults
to the `headless` profile.

```sh
git clone https://github.com/your-org/jsrex && cd jsrex

cargo build --release -p rt-cli                      # headless
cargo build --release -p rt-cli --features desktop   # + GPU, audio, webview, X11
```

There is a second backend. Deno's engine facade (`deno_v8`) can compile either
V8 or QuickJS, so the same runtime, ops and built-in JS build on either:

```sh
cargo build --release -p rt-cli --no-default-features --features quickjs
```

V8 is the default and the supported one; the QuickJS binary is 27.0 MiB stripped
against 67.7 MiB, has no JIT and — Deno's caveat, unchanged — is not for
untrusted input. Size, method and the caveats live in
[`docs/benchmarks/size.md`](./benchmarks/size.md).

`cargo install --path crates/rt-cli` works from a full checkout. The binary
embeds `js/` and `vendor/` and serves them from memory, so the result is a single
self-contained file — copy it and run it, with no runtime tarball alongside.

```sh
jsrex version
jsrex repl
jsrex run ./hello.mjs
jsrex eval "import { signal } from 'rt:std'; console.log(signal(41).value + 1)"
```

`jsrex run <entry> [args...]` forwards the trailing arguments to the script;
`args()` from `rt:os` returns `[<entry>, ...args]` (the path first, like
`process.argv.slice(1)`), so a script can read `const [, ...rest] = args()`.

## Your first server

`serve` binds through `io_uring`; the loop below drives it. One wake is one
kernel drain, one signal batch and one effect flush.

```js
// hello.mjs — jsrex run hello.mjs
import { serve, Response } from 'rt:std'

const server = serve({ host: '127.0.0.1', port: 3000 }, (request) => {
  const url = new URL(request.url, 'http://localhost')
  if (url.pathname === '/health') return Response.json({ ok: true })
  return new Response('hello from jsrex\n', {
    headers: { 'content-type': 'text/plain; charset=utf-8' },
  })
})

console.log(`listening on http://127.0.0.1:${server.port}`)
```

The runtime pumps the server on its own: the process stays alive while a
listener, watcher, timer, or worker is outstanding, and exits when nothing is
left to drive.

```sh
curl -i http://127.0.0.1:3000/
curl -i http://127.0.0.1:3000/health
```

`port: 0` binds an ephemeral port; read `server.port`. The handler is an
ordinary `(Request) => Response` (async is fine). A thrown handler error becomes
a 500, never a wedged loop.

`jsrex serve` owns its listener. Give it a module that **exports** a handler
(`export default (request) => Response`) or a directory to serve; a module that
calls `serve()` itself is a `jsrex run` module, not a `jsrex serve` entry.

The dev loop adds a local CA and a restart on save:

```sh
jsrex serve ./app.js --https --watch
```

See [`dev-server.md`](./guides/dev-server.md).

## Reactivity without a framework

`signal` holds a value, `computed` derives one, `effect` runs when a dependency
changes. Native sources publish into the same system, so a file or socket change
and a JS write land in the same batch.

```js
// counter.mjs — jsrex run counter.mjs
import { serve, signal, computed, batch, Response } from 'rt:std'

const count = signal(0)
const page = computed(() => `views: ${count.value}\n`)

serve({ port: 3001 }, () => {
  batch(() => {
    count.value += 1
  })
  return new Response(page.value, { headers: { 'content-type': 'text/plain' } })
})
```

Watch a file with `fileSignal`:

```js
import { fileSignal, effect } from 'rt:std'

const config = fileSignal('./config.json')
effect(() => {
  const bytes = config.value
  if (bytes instanceof Uint8Array) console.log(new TextDecoder().decode(bytes))
})
```

`fileSignal` is inotify-backed; the change wakes the loop. There is no timer
poll and no interval in the runtime.

## Routing

`router()` matches in registration order and the first match wins.

```js
import { serve, router, Response } from 'rt:std'

const routes = router()
  .get('/', () => new Response('home\n'))
  .get('/users/:id', (request, { params }) => Response.json({ id: params.id }))
  .mount('/assets', (request) => new Response('asset\n'))
  .host('*.example.com', () => new Response('wildcard\n'))
  .fallback(() => new Response('not found\n', { status: 404 }))

serve({ port: 3002 }, routes.handler)
```

Host patterns are exact or `*.suffix`; `*` matches every host. Path patterns are
exact, trailing `*`, or `:param` segments. `mount(prefix, handler)` matches the
prefix and below. `proxy(host, target)` forwards to an upstream; the upstream
body is relayed as a stream under per-tick backpressure.

TLS with SNI and hot reload:

```js
serve(
  {
    port: 443,
    tls: {
      identities: [
        { names: ['site.example'], certPath: '/etc/tls/site.crt', keyPath: '/etc/tls/site.key' },
        { names: ['*.preview.example'], certPath: '/etc/tls/preview.crt', keyPath: '/etc/tls/preview.key' },
      ],
      default: { certPath: '/etc/tls/default.crt', keyPath: '/etc/tls/default.key' },
      reload: true,
    },
  },
  routes.handler,
)
```

## Your first deployable app

A deployable app is a module exporting `fetch(Request) -> Response`. It runs in
its own worker behind a host route.

```js
// site/index.js
export const fetch = (request) => {
  const url = new URL(request.url, 'http://app.local')
  if (url.pathname === '/health') return Response.json({ ok: true })
  return Response.json({
    host: request.headers.get('host'),
    path: url.pathname,
    method: request.method,
  })
}
```

```sh
jsrex deploy ./site --to https://node.example --host site.example \
  --token-file /run/secrets/deploy.token
```

A pure static bundle needs no `fetch`; the entry is only imported when it is a
JS module, so point `--entry` at the HTML file:

```sh
jsrex deploy ./public --to https://node.example --host site.example \
  --entry index.html --token-file /run/secrets/deploy.token
```

The bundle directory becomes the worker's root, so `/style.css` resolves next to
`index.html`. A handler may return a `ReadableStream`; responses stream as
HTTP/1.1 chunked or HTTP/2 DATA. Read `request.body` as a stream, or
`request.bytes()` to collect it (see [`streaming.md`](./guides/streaming.md)).

Objects are the stateless half of the same table: no bundle, no worker.
`put` is content-addressed (`body:<sha256>`), so identical bytes share one blob
across routes, and `ttl`/`tag`/`temporary` work like Femta's object records.

```js
await apps.objects.put({
  host: 'site.example',
  path: '/hello',
  body: 'hello\n',
  headers: { 'content-type': 'text/plain' },
  tag: 'release-42',
  ttl: 3600,
})
```

`apps.gc({ keep: 2 })` expires temporary/expired objects and prunes staged
versions, keeping the newest two plus the active one. `apps.versions(host)`
lists staged versions and `apps.rollback(host)` re-pushes the previous one.

## Set up a node that accepts deploys

A deploy node is a `deployServe()` primitive: a listener, a durable app table,
and a control endpoint. It does not list hosts or apps in code — they arrive as
pushes and are replayed from the app table after a restart. Keys come from
`jsrex deploy keygen`; the private key stays off the node.

```js
// node.mjs — jsrex run node.mjs
import { deployServe, readFile } from 'rt:std'

const { keys } = JSON.parse(
  await readFile('/etc/jsrex/deploy-key.pub.json', { encoding: 'utf8' }),
)

const node = await deployServe({
  root: '/var/lib/jsrex/apps',
  keys,
  port: 443,
  tls: { certPath: '/etc/tls/node.crt', keyPath: '/etc/tls/node.key', reload: true },
})

console.log('deploy node listening on :443')
```

Everything is configurable without rebuilding the routing model: `path`,
`routes(router)` hooks (health checks, proxies), a custom `fallback`, an
existing `apps` table, or `load: false`. The returned handle exposes `server`,
`apps`, `handler`, `deploy`, `probe`, and `close()`.

State changes serialize per host, and the JWT flow has in-process replay,
revocation and rate-limit guards:

```js
const node = await deployServe({
  root, keys, port: 443,
  rateLimit: { limit: 30, windowMs: 60_000 },
  onDeploy: ({ principal, host, version, status, duration }) => audit.log({ host, version, status }),
})

const incision = node.probe({ ttl: 30_000 })
console.log(`inspect once at ${incision.path}`) // then it disappears
```

Probes are incisions, not scrapes: one temporary route, one snapshot, gone.

```sh
# once, on a trusted machine
jsrex deploy keygen --out ./keys                    # deploy-key.json is 0600
scp keys/deploy-key.pub.json node:/etc/jsrex/

# per deployment
jsrex deploy token --key ./keys/deploy-key.json \
  --scope 'site.example,*.preview.example' --ttl 900 > /tmp/deploy.token

jsrex deploy ./site --to https://node.example --host site.example \
  --token-file /tmp/deploy.token

jsrex deploy --list  --to https://node.example --token-file /tmp/deploy.token
jsrex deploy --remove site.example --to https://node.example --token-file /tmp/deploy.token
```

Tokens are Ed25519 JWTs scoped to hostnames and expiring after `--ttl` seconds.
A scoped token cannot deploy, list or remove another host. See
[`deploy.md`](./deploy/deploy.md) for the full auth and lifecycle story.

## Ship one file

```sh
jsrex compile ./hello.mjs --out ./hello
./hello
```

The output is the `jsrex` binary with the entry and its reachable modules
appended. Vendored packages and non-code assets are kept. The built-in modules,
`vendor/` and the nearest `importmap.json` travel with it, so there is no runtime
directory and nothing is extracted.

A build script can assemble the same bundle with `rt:compile`:

```js
import { addBlob, addFile, addDir, compile } from 'rt:compile'

await addBlob('main.mjs', "import { double } from './lib/math.mjs'\nconsole.log(double(21))")
await addFile('lib/math.mjs', new Blob(['export const double = (n) => n * 2']))
await addDir('assets', new Map([['note.txt', 'hello']]))
await compile({ entry: 'main.mjs', out: './app' })
```

`addDir` accepts a `FileSystemDirectoryHandle`, a `Map`, or a plain object.

## Where to go next

- [`deploy.md`](./deploy/deploy.md) — bundle format, token scopes, hot swap,
  persistence, router/proxy, error codes.
- [`config.md`](./guides/config.md) — the two roots, `config.json`, and how a user
  checkout or a system node is configured.
- [`durable-objects.md`](./data/durable-objects.md) — `rt:cells`: durable state,
  commits, `watch` deltas.
- [`decisions.md`](./internals/decisions.md) — why io_uring, zero-copy, the two handoff
  planes, and what is deliberately not built.
- [`examples/bench_serve.js`](../examples/bench_serve.js) — a server with no
  allocation in steady state.

The gate, if you change something:

```sh
sh scripts/test.sh                            # every Rust test binary, in parallel
cargo test -p rt-core --features engine       # the V8 engine suite
jsrex test 'js/test/**/*.smoke.js'            # every JS surface suite
jsrex test 'js/test/fixtures/runner/*.test.*' # runner conformance fixtures
```

Budgets and the rules behind them are in [`AGENTS.md`](../AGENTS.md) §5.
