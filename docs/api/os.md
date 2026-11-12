# `rt:os` — time, processes, signals and metrics

```js
import {
  timeSignal, procSignal, onSignal, metrics, args, unwatch, which, PATH, SIG, ops,
} from 'rt:os'
```

Every export is a thin shell over `core.op`. There are no handles and no
callbacks: watchers are native cells, and the per-tick drain writes their current
value onto the returned signal inside one `batch()`.

## timeSignal

```js
timeSignal(ms)
```

Ticks every `ms` milliseconds. `.value` is a `u64` count of ticks fired so far.

```js
import { effect, timeSignal } from 'rt:std'

const tick = timeSignal(250)
effect(() => {
  if (tick.value % 4 === 0) console.log('once a second')
})
```

Built on the native `TimerSource`; it costs no reactor slot.

## `procSignal(pid)`

Fires when process `pid` exits, watched through a `pidfd`.

```js
const exited = procSignal(child.pid)
effect(() => {
  if (exited.value !== null) console.log('child exited', exited.value.pid)
})
```

`.value` is `null` while the process runs, then `{ pid }`.

## `onSignal(signo)`

Fires each time OS signal `signo` is delivered. `.value` is a delivery count.

```js
const term = onSignal(SIG.SIGTERM)
effect(() => {
  if (term.value > 0) shutdown()
})
```

The runtime installs one process-wide handler per watched signal and publishes
an absolute delivery count; a process-directed signal therefore reaches the
loop whichever thread the kernel picks, and no delivery is lost between ticks.

| Constant | Number |
| --- | --- |
| `SIG.SIGHUP` | 1 |
| `SIG.SIGINT` | 2 |
| `SIG.SIGQUIT` | 3 |
| `SIG.SIGUSR1` | 10 |
| `SIG.SIGUSR2` | 12 |
| `SIG.SIGTERM` | 15 |

## `metrics()`

The runtime's own numbers as live signals — a dashboard for the process you are
running in.

```js
const { connectionCount, inFlightOps, cellCount, tickCount } = metrics()
console.log(tickCount.value)
```

Each is a signal. `inFlightOps` is read off the ring; `tickCount` counts loop
ticks.

## `args()`

The script arguments as `[<entry>, ...userArguments]`, matching
`process.argv.slice(1)`.

```js
const [entry, ...rest] = args()
```

Trailing arguments after `jsrex run ./app.js` are forwarded.

## `unwatch(target)`

Dispose a watcher. Accepts a signal returned by this module, a signal with a
`cellId`, or a bare cell id. Returns whether a watcher was found.

```js
unwatch(tick)   // equivalent to tick.dispose()
```

Signals created inside [`scope()`](./async.md#scope) are unwatched automatically.

## `exec(program, args)`

Replace the current process image with `program`, keeping the pid and every open
descriptor. Pipes attached to this process stay attached, which is what makes an
in-place restart possible (the MCP server reloads itself this way).

```js
import { exec } from 'rt:os'

exec('/usr/local/bin/jsrex', ['run', 'app.js'])
```

On success the new image starts in the same process and this call never returns.
On failure it throws an `Error` (a missing or non-executable program).

## `which(name)`

The absolute path of the first executable named `name` on `$PATH`, or `null`.

```js
import { which } from 'rt:os'

const cp = which('cp')   // '/usr/bin/cp'
```

A name containing `/` is checked directly. Empty `PATH` components mean the
current directory.

## `PATH`

The process `$PATH` as a string-like value that is also a namespace of latent
commands:

```js
import { PATH } from 'rt:os'

console.log(PATH)                        // /usr/local/bin:/usr/bin:/bin
const out = await PATH.cp('src/', 'dst/').output()
```

`PATH.cp` is a [`LatentCommand`](#latentcommand): calling it builds an
[`rt:process` `Command`](./process.md#command) whose program is resolved with
[`which`](#whichname) at call time. Trailing arguments become the command's
`args`. A leading options object is passed through to `Command` (`cwd`, `env`,
stdio, `signal`, …); `with(options)` binds options up front:

```js
const git = PATH.git.with({ cwd: '/repo' })
const { stdout } = await git('status', '--short').output()
```

`PATH` is a snapshot of `$PATH` taken when the module is loaded; command names
are resolved at call time.

## `LatentCommand`

A command waiting for its arguments. `PATH.cmd` returns one; calling it returns
a `Command`. `.program` is the bare name and `.path` the resolved executable.

```js
const cp = PATH.cp
cp instanceof LatentCommand   // true
await cp('-r', 'src/', 'dst/').output()
```

## `ops`

The frozen op-name map, mirrored from `rt-os::ops`. Exported for tests.

## Notes

- Values are counts, not timestamps. Read the current time with
  `performance.now()` or `Date.now()`.
- A signal's `.value` is updated by the runtime drain, so reading it inside an
  `effect` shows the state for the current tick.
- Desktop actions (clipboard, `open`, `notify`) live in
  [`rt:desktop`](./desktop.md), not here.
