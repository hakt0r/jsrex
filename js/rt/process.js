// rt:process — child processes with the `Deno.Command` experience (Track F).
//
//   import { Command, sh } from 'rt:process'
//
//   const out = await new Command('/bin/echo', { args: ['hi'] }).output()
//
//   const child = new Command('/bin/cat', { stdin: 'piped' }).spawn()
//   child.stdin.write('one\ntwo\n')
//   child.stdin.end()
//   for await (const line of child.stdout.lines()) console.log(line)
//
// Promises for one-shots (`output`/`status`), async-iterable streams for the
// rest, and `{ encoding }` where you want text: no EventEmitter anywhere. Every
// native touch goes through the single `core.op(name, ...args)` bridge
// (CONTRACTS §3).

const OP = Object.freeze({
  SPAWN: 'op_os_spawn',
  READ: 'op_os_read',
  WRITE: 'op_os_write',
  CLOSE_STDIN: 'op_os_close_stdin',
  KILL: 'op_os_kill',
  WAIT: 'op_os_wait',
  OUTPUT: 'op_os_output',
  STATUS: 'op_os_status',
  EXE: 'op_os_exe',
})

const STDOUT = 0
const STDERR = 1
const LF = 0x0a
const CR = 0x0d

const MODES = new Set(['piped', 'null', 'inherit'])

/** Signal numbers `kill`/`signal` understand; extend as needed. */
export const SIGNALS = Object.freeze({
  SIGHUP: 1,
  SIGINT: 2,
  SIGQUIT: 3,
  SIGKILL: 9,
  SIGUSR1: 10,
  SIGUSR2: 12,
  SIGTERM: 15,
})

const SIGNAL_NAMES = Object.freeze(
  Object.fromEntries(Object.entries(SIGNALS).map(([name, n]) => [n, name])),
)

/** The `core.op` bridge; the only door to native code. */
function op (name, ...args) {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:process: "${name}" needs the jsrex runtime (core.op is unavailable)`)
  }
  return core.op(name, ...args)
}

/** The absolute path of the running jsrex binary. */
export const execPath = () => op(OP.EXE)

/** A signal name or number → its number. */
export function signalNumber (signal) {
  if (typeof signal === 'number') return signal
  const n = SIGNALS[signal]
  if (n === undefined) throw new TypeError(`rt:process: unknown signal ${signal}`)
  return n
}

/** A signal number → its canonical name (`SIGKILL`), or null. */
export function signalName (n) {
  if (n == null) return null
  return SIGNAL_NAMES[n] ?? `SIG${n}`
}

/** Normalize one stdio option to `{ mode, encoding }`. */
function stdio (value, fallback) {
  if (value == null) return { mode: fallback, encoding: null }
  if (typeof value === 'string') {
    if (!MODES.has(value)) throw new TypeError(`rt:process: bad stdio mode ${JSON.stringify(value)}`)
    return { mode: value, encoding: null }
  }
  if (typeof value === 'object') return { mode: 'piped', encoding: value.encoding ?? null }
  throw new TypeError('rt:process: stdio must be a string or { encoding }')
}

/** Build the native spawn args and the encodings the streams decode with. */
function normalize (cmd, options) {
  if (typeof cmd !== 'string' || cmd.length === 0) {
    throw new TypeError('rt:process: Command needs a non-empty program string')
  }
  const stdin = stdio(options.stdin, 'inherit')
  const stdout = stdio(options.stdout, 'piped')
  const stderr = stdio(options.stderr, 'piped')
  return {
    spec: {
      prog: cmd,
      args: (options.args ?? []).map(String),
      cwd: options.cwd ?? null,
      env: options.env ? Object.entries(options.env).map(([k, v]) => [k, String(v)]) : [],
      clearEnv: Boolean(options.clearEnv),
      uid: options.uid ?? null,
      gid: options.gid ?? null,
      stdinMode: stdin.mode,
      stdoutMode: stdout.mode,
      stderrMode: stderr.mode,
      bufSize: options.bufSize ?? 65536,
      fds: (options.fds ?? []).map((fd) => {
        const value = Number(fd)
        if (!Number.isInteger(value) || value < 0) throw new TypeError('rt:process: fds must be non-negative integers')
        return value
      }),
    },
    encodings: { stdout: stdout.encoding, stderr: stderr.encoding },
  }
}

function decode (bytes, encoding) {
  return encoding ? new TextDecoder(encoding).decode(bytes) : bytes
}

function releaseChunk (chunk) {
  if (typeof chunk.release === 'function') chunk.release()
}

function outcome (reply) {
  return { code: reply.code ?? null, success: reply.success, signal: signalName(reply.signal) }
}

/**
 * A command to run. `output()`/`status()` run it once to completion; `spawn()`
 * starts it and hands back a live [`ChildProcess`].
 */
export class Command {
  constructor (cmd, options = {}) {
    const { spec, encodings } = normalize(cmd, options)
    this.cmd = cmd
    this.options = options
    this._spec = spec
    this._encodings = encodings
  }

  /** Run to completion: `{ code, success, signal, stdout, stderr }`. */
  async output () {
    const reply = await op(OP.OUTPUT, this._spec)
    return {
      ...outcome(reply),
      stdout: decode(reply.stdout, this._encodings.stdout),
      stderr: decode(reply.stderr, this._encodings.stderr),
    }
  }

  /** Run to completion: `{ code, success, signal }`. */
  async status () {
    return outcome(await op(OP.STATUS, this._spec))
  }

  /** Start the command; returns a [`ChildProcess`] synchronously. */
  spawn () {
    const child = new ChildProcess(op(OP.SPAWN, this._spec), this._encodings)
    watchAbort(child, this.options.signal)
    return child
  }
}

/** A running child: `.pid`, `.stdin`, `.stdout`, `.stderr`, `.status`, `.kill`. */
export class ChildProcess {
  constructor (reply, encodings) {
    this.pid = reply.pid
    this._handle = reply.handle
    this.stdout = reply.stdout ? new Readable(reply.handle, STDOUT, encodings.stdout) : null
    this.stderr = reply.stderr ? new Readable(reply.handle, STDERR, encodings.stderr) : null
    this.stdin = reply.stdin ? new Writable(reply.handle) : null
    this.status = op(OP.WAIT, reply.handle).then(outcome)
  }

  /** Send `signal` (name or number; default `SIGTERM`). */
  kill (signal = 'SIGTERM') {
    return op(OP.KILL, this._handle, signalNumber(signal))
  }
}

/**
 * A readable output stream: async-iterable over zero-copy arena views. The
 * iterator yields owned views; `release()` each chunk (or let GC) so the pipe
 * slot can be reused. `lines()`/`text()` release internally.
 */
class Readable {
  constructor (handle, which, encoding) {
    this._handle = handle
    this._which = which
    this._encoding = encoding
    this._done = false
  }

  async *[Symbol.asyncIterator] () {
    while (!this._done) {
      const reply = await op(OP.READ, this._handle, this._which)
      if (reply.eof) {
        this._done = true
        return
      }
      yield globalThis.core.view(reply.ref, true)
    }
  }

  /** Every chunk, concatenated into one `Uint8Array`. */
  bytes () {
    return collect(this)
  }

  /** Every chunk, decoded to text (utf-8 unless an encoding was given). */
  async text () {
    return new TextDecoder(this._encoding ?? 'utf-8').decode(await collect(this))
  }

  /** An async iterator of decoded lines (a trailing partial line is yielded). */
  async *lines () {
    const decoder = new TextDecoder(this._encoding ?? 'utf-8')
    let parts = []
    for await (const chunk of this) {
      const pieces = splitLines(chunk)
      releaseChunk(chunk)
      for (const piece of pieces) {
        if (piece === LINE_BREAK) {
          yield decodeLine(decoder, parts)
          parts = []
          continue
        }
        parts.push(piece)
      }
    }
    if (parts.length > 0) yield decodeLine(decoder, parts)
  }

  /** Shell-style piping: every chunk of this stream flows into `dest`. */
  pipeTo (dest) {
    return pipe(this, dest)
  }
}

/** A writable stdin: ordered, backpressured `write`/`end`. */
class Writable {
  constructor (handle) {
    this._handle = handle
    this._tail = Promise.resolve()
    this._closed = false
  }

  /** Write a string or bytes; the returned promise resolves once accepted. */
  write (data) {
    if (this._closed) return Promise.reject(new Error('rt:process: stdin is closed'))
    const bytes = toBytes(data)
    this._tail = this._tail.then(() => op(OP.WRITE, this._handle, bytes))
    return this._tail
  }

  /** Optionally write `data`, then close stdin (the child reads EOF). */
  end (data) {
    if (this._closed) return this._tail
    if (data !== undefined && data !== null) this.write(data)
    this._closed = true
    this._tail = this._tail.then(() => op(OP.CLOSE_STDIN, this._handle))
    return this._tail
  }
}

/** A tagged template for quick shell commands: ``sh`echo ${x} | wc -c` ``. */
export function sh (strings, ...values) {
  let cmd = strings[0]
  for (let i = 0; i < values.length; i++) cmd += quote(values[i]) + strings[i + 1]
  return new Command('/bin/sh', { args: ['-c', cmd] })
}

function quote (value) {
  return `'${String(value).replace(/'/g, `'\\''`)}'`
}

/** Kill `child` when `signal` aborts (a no-op without a signal). */
function watchAbort (child, signal) {
  if (!signal) return
  if (signal.aborted) return void child.kill()
  const onAbort = () => child.kill()
  signal.addEventListener('abort', onAbort, { once: true })
  const detach = () => signal.removeEventListener('abort', onAbort)
  child.status.then(detach, detach)
}

async function pipe (source, dest) {
  for await (const chunk of source) {
    await dest.write(chunk)
    releaseChunk(chunk)
  }
  await dest.end()
  return dest
}

async function collect (iterable) {
  const chunks = []
  for await (const chunk of iterable) {
    chunks.push(new Uint8Array(chunk))
    releaseChunk(chunk)
  }
  return concat(chunks)
}

function concat (chunks) {
  if (chunks.length === 1) return chunks[0]
  let total = 0
  for (const chunk of chunks) total += chunk.length
  const out = new Uint8Array(total)
  let at = 0
  for (const chunk of chunks) {
    out.set(chunk, at)
    at += chunk.length
  }
  return out
}

const LINE_BREAK = null

function splitLines (chunk) {
  const pieces = []
  let start = 0
  for (let i = 0; i < chunk.length; i++) {
    if (chunk[i] !== LF) continue
    pieces.push(copyLine(chunk, start, i), LINE_BREAK)
    start = i + 1
  }
  if (start < chunk.length) pieces.push(copyLine(chunk, start, chunk.length))
  return pieces
}

function copyLine (chunk, from, to) {
  let end = to
  if (end > from && chunk[end - 1] === CR) end -= 1
  return chunk.slice(from, end)
}

function decodeLine (decoder, parts) {
  return decoder.decode(parts.length === 1 ? parts[0] : concat(parts))
}

function toBytes (data) {
  if (data instanceof Uint8Array) return data
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (typeof data === 'string') return new TextEncoder().encode(data)
  throw new TypeError('rt:process: write expects a string, Uint8Array or ArrayBuffer')
}
