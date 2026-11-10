# `rt:serve` — the compile binder

A compiled program has no command line to tell it which port to bind. When the
entry module exports `fetch` (or a `create` factory), the engine calls
`bindEntry` once the entry's top level settles, and the program listens with no
`serve()` call in its own source.

`rt:serve` is not loaded by `jsrex run` or `jsrex deploy`; only
`jsrex compile` arms the binder.

```js
import { bindEntry } from 'rt:serve'
```

## `bindEntry(namespace)`

`namespace` is the entry module's exports. The result is always a plain value,
never a rejection:

- `{ ok: true, host, port }` — listening, or the entry already serves.
- `{ ok: true, host: null, port: 0 }` — a CLI entry that exports neither
  `fetch` nor `create`; nothing was bound.
- `{ ok: false, reason }` — the program could not bind; the engine reports the
  reason and exits non-zero.

The binder leaves a program that already called `serve()` alone: it reuses the
first listener in `rt:net`'s `servers` map instead of binding a second one.

### Address

The program names its own configuration. `bindEntry` takes the app name from the
running executable's file stem (`/usr/local/bin/myapp` → `myapp`) and reads
that section of the app's configuration. For an entry that exports a handler the
address resolves through:

1. the `<app>` section of the app's configuration (`host`, `port`);
2. `127.0.0.1:8787`.

With no name at all no section is read. The runtime never has to know a
particular program's name — that is why the binder is not specialised per
project. There is no environment override: the config file is the only address
source, and `jsrex compile` embeds it so the bundle reads what the app reads.

`create(options)` receives the resolved config section; `fetch(request)` is
mounted directly. A value that is not a request handler is a failed bind, as is
a port outside `0..65535`.

### What the entry may export

| export | result |
| --- | --- |
| `fetch(Request) -> Response` | bound as the handler |
| `create(options) -> app` | called once; `app` must be a handler or `{ handle }` |
| neither | no listener; `{ ok: true, host: null, port: 0 }` |

On success the binder prints `jsrex: listening on http://<host>:<port>`; it is
the only readiness line the binder emits.
