# `rt:os` — time, processes, signals and metrics

```js
import {
  timeSignal, procSignal, onSignal, metrics, args, unwatch, which, PATH, SIG, ops,
  exit, expect_block, expectBlock, waitFd, waitAny, FD,
  kill, uid, gid,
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
| `SIG.SIGRTMIN` | 34 |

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

## `exit(code = 0)`

Terminate the process after the host's own cleanup has run. `code` is truncated
to an integer, with `0` when omitted or non-numeric. Use this when a resident
client or UI thread keeps the process alive after the entry module returns.

```js
import { exit } from 'rt:os'

exit(1)
```

Calls `op_os_exit`; on success it does not return.

## `expect_block(ms)` and `expectBlock(ms)`

Declare that this loop iteration is about to block the thread synchronously for
up to `ms` milliseconds (for example an FFI `poll(2)` call). The watchdog
charges that window against the last heartbeat, so a declared park is not
reported as a stalled loop; a block that overruns the declaration still is.

```js
import { expect_block, expectBlock } from 'rt:os'

expect_block(250)          // snake_case export: rounds and clamps to u32, skips 0
await expectBlock(250)     // camelCase export: floors non-negative values
```

`expect_block` rounds and clamps to `0..0xffffffff`, and skips the op when the
result is `0`. `expectBlock` floors with `Math.max(0, Math.floor(ms))` and always
forwards to `op_os_expect_block`.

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

## `waitFd(fd, events = FD.READABLE, options = {})`

Wait for readiness on a raw fd without reading it, so `recvmsg`/`sendmsg`
payloads and passed descriptors stay untouched. Resolves to the `revents` mask.

```js
const revents = await waitFd(fd, FD.READABLE, { timeout: 2000 })
if (revents & (FD.HANGUP | FD.ERROR)) close()
```

`options.timeout` rejects with `TimeoutError`; `options.signal` cancels through
`op_ring_cancel`; kernel failures reject with `{ errno }`. For a jsrex-owned
Unix stream socket with `SCM_RIGHTS` message I/O, use [`rt:net`'s `unix`](./net.md#unix)
instead.

## `waitAny(fds, options = {})`

Wait for readiness on several raw fds concurrently through io_uring
`POLL_ADD`. Each entry is a number or `{ fd, events }`; `events` defaults to
`FD.READABLE`. Resolves to the ready subset as `[{ fd, events }]` in input
order, or `[]` when `options.timeout` elapses. `timeout: 0` checks once without
waiting. `options.signal` aborts and cancels every pending wait.

```js
import { waitAny, FD } from 'rt:os'

const ready = await waitAny([
  { fd: listener.fd, events: FD.READABLE },
  { fd: client.fd, events: FD.READABLE | FD.WRITABLE },
], { timeout: 100 })
for (const { fd, events } of ready) {
  if (events & FD.READABLE) read(fd)
  if (events & (FD.HANGUP | FD.ERROR)) close(fd)
}
```

No JS poll or sleep loop is involved: every fd is one ring wait and the result
lands when the batch drains.

## `kill(pid, signal = 'SIGTERM')`

Send `signal` (a name such as `'SIGTERM'` or a number) to `pid`.

## `uid()` and `gid()`

The current real user id and group id.

## `FD`

Linux `poll(2)` bits: `READABLE` 1, `PRIORITY` 2, `WRITABLE` 4, `ERROR` 8,
`HANGUP` 16, `INVALID` 32, `PEER_HANGUP` `0x2000`.

## `ops`

The frozen op-name map, mirrored from `rt-os::ops`. Exported for tests.

## Notes

- Values are counts, not timestamps. Read the current time with
  `performance.now()` or `Date.now()`.
- A signal's `.value` is updated by the runtime drain, so reading it inside an
  `effect` shows the state for the current tick.
- Desktop actions (clipboard, `open`, `notify`) live in
  [`rt:desktop`](./desktop.md), not here.
