# `rt:process` — child processes

A Deno.Command-shaped API with promises for one-shots and async iterables for
streams. There is no `EventEmitter` anywhere.

```js
import { Command, ChildProcess, sh, SIGNALS, signalName, signalNumber, execPath } from 'rt:process'
```

## `Command`

```js
const out = await new Command('/bin/echo', { args: ['hi'] }).output()
out.stdout          // Uint8Array (or a string with { encoding: 'utf8' })
out.code            // 0
out.success         // true
out.signal          // null
```

### Options

| Option | Default | Meaning |
| --- | --- | --- |
| `args` | `[]` | Arguments, coerced to strings |
| `cwd` | inherited | Working directory |
| `env` | inherited | Object of extra variables (`clearEnv` drops the rest) |
| `clearEnv` | `false` | Start from an empty environment |
| `stdin` | `'inherit'` | `'piped'`, `'null'`, `'inherit'`, or `{ encoding }` |
| `stdout` | `'piped'` | Same modes |
| `stderr` | `'piped'` | Same modes |
| `bufSize` | `65536` | Read buffer size in bytes |
| `fds` | `[]` | Inherited descriptors mapped onto child fds `3..3 + fds.length` |
| `signal` | — | `AbortSignal`; aborts kill the child |

`{ encoding: 'utf8' }` on a stdio slot decodes that stream to strings.

### Methods

| Method | Result |
| --- | --- |
| `output()` | Runs to completion → `{ code, success, signal, stdout, stderr }` |
| `status()` | Runs to completion → `{ code, success, signal }` |
| `spawn()` | Starts it now → `ChildProcess` |

## `ChildProcess`

```js
const child = new Command('/bin/cat', { stdin: 'piped' }).spawn()

child.stdin.write('one\ntwo\n')
child.stdin.end()

for await (const line of child.stdout.lines()) console.log(line)
```

| Member | Meaning |
| --- | --- |
| `.pid` | OS process id |
| `.stdin` | Writable stream, or `null` |
| `.stdout`, `.stderr` | Readable streams, or `null` |
| `.status` | Promise of `{ code, success, signal }` |
| `.kill(signal = 'SIGTERM')` | Send a signal by name or number |

### Readable streams

- `for await (const chunk of stream)` yields zero-copy `Uint8Array` views.
  Call `chunk.release()` when done, or use a helper.
- `.text()` collects and decodes everything (UTF-8 unless an encoding was set).
- `.bytes()` collects into one `Uint8Array`.
- `.lines()` yields decoded lines; a trailing partial line is yielded.
- `.pipeTo(dest)` forwards every chunk into a writable.

### Writable streams

`write(data)` is ordered and backpressured; `end(data?)` writes then closes.

## `sh` tagged template

```js
import { sh } from 'rt:process'

const result = await sh`printf '%s\n' ${value} | wc -l`.output()
```

Values are shell-quoted, so a value containing spaces or quotes cannot break the
command.

## `execPath()`

The absolute path of the running jsrex binary, for spawning the runtime itself
without relying on `PATH` or `/proc`:

```js
await new Command(execPath(), { args: ['eval', 'console.log(1)'] }).output()
```

## `SIGNALS`, `signalName`, `signalNumber`

```js
SIGNALS.SIGKILL        // 9
signalNumber('SIGTERM') // 15 (throws on an unknown name)
signalName(9)           // 'SIGKILL'
```

## Notes

- `stdin` defaults to inherited; `stdout`/`stderr` default to piped. A piped
  stream you never read applies backpressure to the child.
- Aborting the `signal` passed to `Command` kills the child with `SIGTERM`.
- Process exit is observable reactively with
  [`procSignal(pid)`](./os.md#procsignalpid).
