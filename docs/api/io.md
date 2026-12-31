# `rt:io` — files, directories and environment

```js
import {
  readFile, writeFile, appendFile, stat, readDir,
  mkdir, chmod, rename, remove, env, tracing,
  writeFd, closeFd, dupFd,
  fileSignal, envSignal, OP,
} from 'rt:io'
```

`rt:io` is engine-free. It owns no native handles; every call is shaped here and
executed through `core.op(name, ...args)` by the `rt-io` crate.

## One-shot operations

### `readFile(path, options = {})`

Resolves to a `Uint8Array`, or a string when `options.encoding` is set (any
`TextDecoder` label).

```js
const text = await readFile('/etc/hostname', { encoding: 'utf8' })
const bytes = await readFile('/var/lib/app/data.bin')
```

The result is a zero-copy view over an arena when possible (see
[zero-copy](#zero-copy)). `readFile` consults the compiled-in asset table before
the disk.

### `writeFile(path, data)`

Creates or truncates. `data` is a string or bytes.

```js
await writeFile('/tmp/out.txt', 'hello\n')
```

### `appendFile(path, data)`

Appends, creating the file when missing.

### `stat(path)`

Resolves to a record:

```js
const info = await stat('/var/lib/app')
info.is_file      // boolean
info.is_dir       // boolean
info.is_symlink   // boolean
info.size         // bytes
info.mode         // permission bits
info.mtime        // seconds
```

### `readDir(path)`

Resolves to an array of entries sorted by name. `readDir` has no asset-table
fallback; it is disk-only.

### `mkdir(path)`

`mkdir -p`.

### `chmod(path, mode)`

```js
await chmod('/etc/jsrex/secret.json', 0o600)
```

### `rename(from, to)`

Rename or move.

### `remove(path, { recursive = false } = {})`

Remove a file, symlink or directory. Without `recursive`, a non-empty directory
is an error.

### `writeFd(fd, data)`

Write all of `data` (string or bytes) to an inherited raw descriptor; resolves
the byte count. Partial writes and `EINTR` are retried.

```js
await writeFd(3, 'READY=1\n')
```

### `closeFd(fd)`

Close an inherited raw descriptor.

### `dupFd(fd)`

Duplicate a raw descriptor with close-on-exec (`F_DUPFD_CLOEXEC`); resolves to
the new descriptor number.

```js
const copy = dupFd(listener.fd)
```

### `env(key)`

Returns the value as a string, or `null` when unset.

```js
const home = env('HOME')
```

`env` reads the real environment; it is not reactive. Use `envSignal` when the
value can change under you.

## `tracing()`

Whether verbose tracing is currently enabled. `SIGUSR1` turns it on and
`SIGUSR2` turns it off through the runtime's process-wide signal dispatcher; each
call asks `op_io_trace_enabled` and returns a boolean. Every trace site checks
this first, so a quiet process pays at most one op call per site.

```js
if (tracing()) console.log('verbose tracing is on')
```

When the runtime bridge is unavailable, `tracing()` returns `false` instead of
throwing.

## Reactive resources

### fileSignal

```js
fileSignal(path, options = {})
```

A signal whose `.value` is the file's contents as a `Uint8Array`, or `null` while
the file is missing.

```js
import { effect, fileSignal } from 'rt:std'

const config = fileSignal('./config.json', { encoding: 'utf8' })

effect(() => {
  if (config.value !== null) console.log('config changed')
})
```

- Changes are coalesced per tick: several writes before a drain produce one
  update.
- With `encoding`, the signal is a lazy `computed` that decodes to a string.
- `.dispose()` stops watching. Inside a `scope()`, disposal is automatic.
- The bytes are a borrowed view. To keep them across a change, copy first with
  `sig.value.retain()`.

### envSignal

```js
envSignal(key)
```

A signal whose `.value` is the environment value, or `null`.

```js
const mode = envSignal('APP_MODE')
```

## Zero-copy

Kernel payloads arrive as a view into an arena rather than a copy:

```js
const bytes = await readFile('/big/file') // Uint8Array view
bytes.release()                            // return the slot when done
```

- A view is valid until the arena slot is reused. For a one-shot read, use it and
  drop it. For a `fileSignal`, the borrowed view stays valid until the next
  change.
- `retain()` makes the one permitted copy; call it before holding a value across
  a tick.
- GC eventually releases unreferenced slots, but explicit `release()` keeps
  throughput predictable.

## `OP`

The frozen op-name map (`OP.READ_FILE`, `OP.WRITE_FILE`, …). Exported for tests
and for code that must name an op directly. Applications should not call
`core.op` themselves.

## Notes

- `readFile` and `stat` consult the compiled-in asset table first, so bundled
  files and `vendor/` work without extraction.
- There is no `open`/`read`/`close` file-handle API in `rt:io`; the supported path
  is the one-shot call or `fileSignal`.
- The environment is the real process environment, not a config file. See
  [`config.js`](../guides/config.md) for structured settings.
