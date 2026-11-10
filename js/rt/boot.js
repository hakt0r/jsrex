((globalThis) => {
  const ops = Deno.core.ops;
  const noop = () => {};

  // V8 fast-call ops can surface a failed `Result` as `undefined`; callers rely
  // on `instanceof Error`, so normalize at the only bridge they use.
  const as_error = (error, name) =>
    error instanceof Error ? error : new Error(`jsrex: ${name} failed${error == null ? "" : `: ${error}`}`);

  // `deno_error` names io::Error classes on the Rust side; deno_core only
  // registers the ECMAScript builtins, so an unregistered class drops the
  // message and surfaces as a bare `TypeError`. Register every class the op
  // boundary can emit before any module can call an op.
  const IO_ERROR_CLASSES = [
    "NotFound",
    "PermissionDenied",
    "ConnectionRefused",
    "ConnectionReset",
    "ConnectionAborted",
    "NotConnected",
    "AddrInUse",
    "AddrNotAvailable",
    "BrokenPipe",
    "AlreadyExists",
    "InvalidData",
    "TimedOut",
    "Interrupted",
    "WriteZero",
    "UnexpectedEof",
    "WouldBlock",
    "IsADirectory",
    "NetworkUnreachable",
    "NotADirectory",
  ];
  if (typeof Deno.core.registerErrorBuilder === "function") {
    for (const className of IO_ERROR_CLASSES) {
      try {
        Deno.core.registerErrorBuilder(
          className,
          (message) => Object.assign(new Error(message), { name: className }),
        );
      } catch (error) {
        noop();
      }
    }
  }

  globalThis.__jsrexIsWorker = typeof ops.op_worker_is_worker === "function"
    ? ops.op_worker_is_worker() === true
    : false;

  // --- minimal Web text codecs (the JS surfaces use them) --------------------
  // `deno_core` exposes `Deno.core.encode`/`decode` (V8's UTF-8); the jsrex JS
  // modules expect the standard `TextEncoder`/`TextDecoder` globals.
  if (typeof globalThis.TextEncoder === "undefined") {
    globalThis.TextEncoder = class TextEncoder {
      constructor() {
        this.encoding = "utf-8";
      }
      encode(text = "") {
        return Deno.core.encode(String(text));
      }
      encodeInto(text, dest) {
        const s = String(text);
        // Header text and most bodies are ASCII: write them straight into the
        // destination instead of allocating a fresh buffer through an op call.
        const limit = Math.min(s.length, dest.length);
        let i = 0;
        while (i < limit) {
          const code = s.charCodeAt(i);
          if (code > 0x7f) break;
          dest[i] = code;
          i += 1;
        }
        if (i === limit) return { read: i, written: i };
        const bytes = Deno.core.encode(s.slice(i));
        const n = Math.min(bytes.length, dest.length - i);
        dest.set(bytes.subarray(0, n), i);
        return { read: s.length, written: i + n };
      }
    };
  }
  if (typeof globalThis.TextDecoder === "undefined") {
    globalThis.TextDecoder = class TextDecoder {
      constructor(label = "utf-8", options = {}) {
        this.encoding = String(label).toLowerCase();
        this.fatal = Boolean(options.fatal);
        this.ignoreBOM = Boolean(options.ignoreBOM);
      }
      decode(bytes = null) {
        if (bytes == null) return "";
        if (typeof bytes === "string") return bytes;
        const view =
          bytes instanceof Uint8Array
            ? bytes
            : new Uint8Array(bytes.buffer ?? bytes, bytes.byteOffset ?? 0, bytes.byteLength ?? bytes.length ?? 0);
        return Deno.core.decode(view);
      }
    };
  }

  // --- cellId -> signal bindings, populated as modules register interest -----
  // Each entry is { sig, rich }; `rich` says whether the cell carries a payload
  // that needs `op_sig_cell_fetch` rather than the cheap numeric read.
  const cellSignals = new Map();
  let workersSpawned = typeof ops.op_worker_is_worker === "function" && ops.op_worker_is_worker() === true;
  let sigTick = 0;

  function watchCell(cell, sig) {
    if (cell == null || sig == null) return;
    let rich = false;
    try {
      rich = ops.op_sig_cell_rich(cell) === true;
    } catch (error) {
      noop();
    }
    cellSignals.set(cell, { sig, rich });
  }

  globalThis.__registerCell = (cell, sig, rich) => {
    if (sig != null) cellSignals.set(cell, { sig, rich: rich === true });
    return cell;
  };

  // --- the single JS<->native bridge -----------------------------------------
  globalThis.core = {
    op(name, ...args) {
      // `op_sig_watch` is a pure-JS registration: there is no native op. It
      // records the cell -> signal binding the tick's `__applyBatch` uses, then
      // returns without touching the native op table.
      if (name === "op_sig_watch") {
        watchCell(args[0], args[1]);
        return undefined;
      }
      const fn = ops[name];
      if (typeof fn !== "function") {
        throw new Error(`jsrex: unknown op ${name}`);
      }
      if (name === "op_worker_spawn") workersSpawned = true;
      try {
        return fn(...args);
      } catch (error) {
        throw as_error(error, name);
      }
    },
  };

  // --- arena views: results alias the arena, never a copy (CONTRACTS §7) ------
  const ARENA_REF = Symbol("jsrex.arenaRef");
  const registry =
    typeof FinalizationRegistry === "function"
      ? new FinalizationRegistry((ref) => {
          try {
            ops.op_core_release(ref.arena, ref.offset, ref.len);
          } catch (error) {
            noop();
          }
        })
      : null;

  function releaseView(view) {
    const ref = view[ARENA_REF];
    if (!ref || !view._owned) return;
    try {
      if (registry) registry.unregister(view);
    } catch (error) {
      noop();
    }
    delete view[ARENA_REF];
    ops.op_core_release(ref.arena, ref.offset, ref.len);
  }

  // `core.view(ref, owned)` -> a Uint8Array aliasing the arena `ref`, no copy.
  // `owned` views carry explicit release + a GC finalizer (one-shot refs:
  // readFile, fetch). Borrowed views (net recv, fileSignal) are released
  // natively at the end of the tick; `retain()` is the one permitted copy.
  function makeView(ref, owned) {
    const buf = ops.op_core_arena(ref.arena);
    const view = new Uint8Array(buf, ref.offset, ref.len);
    Object.defineProperty(view, ARENA_REF, { value: ref, configurable: true });
    Object.defineProperty(view, "arena", { value: ref.arena, configurable: true });
    Object.defineProperty(view, "_owned", { value: !!owned, configurable: true });
    view.release = () => releaseView(view);
    view.retain = () => {
      // The one permitted, named copy: copy, then detach from the arena.
      const copy = new Uint8Array(view);
      releaseView(view);
      return copy;
    };
    if (owned && registry) registry.register(view, ref, view);
    return view;
  }

  globalThis.core.arena = (id) => ops.op_core_arena(id);
  globalThis.core.view = makeView;
  globalThis.core.refOf = (view) => (view == null ? null : view[ARENA_REF] ?? null);
  globalThis.core.release = (target) => {
    if (target && target[ARENA_REF]) {
      if (target._owned) releaseView(target);
      return;
    }
    if (target && typeof target.arena === "number") {
      ops.op_core_release(target.arena, target.offset, target.len);
    }
  };

  // `batch` comes from rt:signals; resolve it lazily so the bootstrap stays a
  // plain script. Until it lands, updates are still applied, just unbatched.
  let batchFn = null;
  try {
    import("rt:signals").then(
      (m) => { batchFn = m.batch; },
      noop,
    );
  } catch (error) {
    noop();
  }

  // A native result that is a `BufRef` (`{arena, offset, len}`) becomes a
  // borrowed view over the arena; anything else passes through unchanged.
  function toView(value) {
    if (value && typeof value === "object" && typeof value.arena === "number") {
      return globalThis.core.view(value, false);
    }
    return value;
  }

  // Apply one drained batch (from op_sig_drain) inside ONE batch() so a single
  // drain produces a single effect flush (contracts.md §4).
  function applyUpdates(updates) {
    for (const update of updates || []) {
      const cell = Array.isArray(update) ? update[0] : update.cell;
      const entry = cellSignals.get(cell);
      if (!entry) continue;
      try {
        let value = entry.rich
          ? ops.op_sig_cell_fetch(cell)
          : ops.op_sig_cell_read(cell);
        if (!entry.rich && Number.isNaN(value)) {
          // A cheap-probe cell that actually holds a rich payload.
          value = ops.op_sig_cell_fetch(cell);
        }
        entry.sig.value = toView(value);
      } catch (error) {
        noop();
      }
    }
  }

  globalThis.__applyBatch = (updates) => {
    if (batchFn) batchFn(() => applyUpdates(updates));
    else applyUpdates(updates);
  };

  // One loop tick: one CQ drain, one drained batch, one effect flush. Worker
  // arrivals are reaped into the same cell batch; the per-surface flushes
  // (`__flushNet` from rt:net, `__flushHttp`, `__flushQuic`, `__flushUi`) run
  // inside that batch so handler side-effects and cell updates flush together.
  // A module may drive one tick by hand, so the drain stays here.
  globalThis.__jsrexTick = async () => {
    globalThis.__jsrexTicking = true;
    ops.op_ring_drain();
    if (typeof ops.op_core_tasks === 'function') ops.op_core_tasks();
    if (workersSpawned && typeof ops.op_worker_drain === "function") ops.op_worker_drain();
    // With no watched cell the batch is unobservable; drain every few ticks so
    // native update buffers stay bounded.
    const updates = cellSignals.size > 0 || sigTick++ % 16 === 0 ? ops.op_sig_drain() : undefined;
    const run = () => {
      applyUpdates(updates);
      if (typeof globalThis.__flushNet === "function") globalThis.__flushNet();
      if (typeof globalThis.__flushBus === "function") globalThis.__flushBus();
      if (typeof globalThis.__flushHttpDispatch === "function") globalThis.__flushHttpDispatch();
      if (typeof globalThis.__flushQuic === "function") globalThis.__flushQuic();
      if (typeof globalThis.__flushUi === "function") globalThis.__flushUi();
    };
    if (batchFn) batchFn(run);
    else run();
    // One microtask turn so a handler whose awaits resolved here answers now.
    await null;
    if (typeof globalThis.__flushHttpRespond === "function") {
      if (batchFn) batchFn(globalThis.__flushHttpRespond);
      else globalThis.__flushHttpRespond();
    }
    globalThis.__jsrexTicking = false;
  };

  // Event-driven loop. Awaits reactor readiness, runs exactly one tick, and
  // repeats: ring readiness — not a JS timer — sets the cadence, so ring-backed
  // sources (plaintext/HTTPS servers, QUIC, `fileSignal`'s inotify) are pumped as
  // fast as the kernel delivers events. `ms` is only the idle fallback for
  // sources with no kernel wake (timers, `envSignal`, shared signals). Still one
  // CQ drain ⇒ one effect flush per wakeup (CONTRACTS §4).
  //
  // The engine starts this itself; scripts never call it. `pins` holds the loop
  // open for JS-owned work the native state cannot see (timers, workers), and
  // for the entry module while its top level is still evaluating.
  let pins = 0
  globalThis.__jsrexPin = () => { pins += 1 }
  globalThis.__jsrexUnpin = () => { if (pins > 0) pins-- }

  // The first await parks until the reactor has work and then routes it; the
  // tick only drives JS. `pinned` keeps the loop waiting for JS-owned work
  // (timers, workers) that ends the process later; with nothing pinned an idle
  // runtime returns immediately.
  //
  // A test may replace `globalThis.core` with a mock to exercise the JS surface
  // without the engine. The pump exists to serve the native reactor, so it stops
  // as soon as the bridge is not the one this bootstrap installed.
  const native_op = globalThis.core?.op

  const report = (error) => {
    const detail = error instanceof Error ? (error.stack ?? error.message) : String(error)
    ops.op_core_print('stderr', `${detail}\n`)
  }

  // One wait. A handler that throws reaches `op_core_wait` as a drained
  // exception; with nothing pinned the process owns the continuation, so the
  // loop reports it and keeps serving. While pinned (module top level, timers,
  // workers) the error belongs to that code and ends the run.
  const next = (every) =>
    ops.op_core_wait(every, pins > 0 ? 1 : 0).catch((error) => {
      if (pins > 0) throw error
      report(error)
      return false
    })

  globalThis.__jsrexRun = async (ms = 16) => {
    const every = Number(ms) > 0 ? Math.floor(Number(ms)) : 16
    for (;;) {
      if (globalThis.core?.op !== native_op) return
      const idle = await next(every)
      if (idle && pins === 0) return
      await globalThis.__jsrexTick()
    }
  }

  // --- console ---------------------------------------------------------------
  const stringify = (value) => {
    if (typeof value === "string") return value;
    // Boxed strings (rt:os `PATH`) print as their value, not as a JSON string.
    if (value instanceof String) return value.valueOf();
    try {
      const json = JSON.stringify(value);
      return json === undefined ? String(value) : json;
    } catch {
      return String(value);
    }
  };
  const INDENT = '  '
  let indent = 0
  const pad = () => INDENT.repeat(indent)
  const emit = (stream, text) => ops.op_core_print(stream, pad() + text)
  const block = (lines) => lines.join('\n' + pad())
  const write = (stream) => (...args) =>
    emit(stream, args.map(stringify).join(" "));

  const counts = new Map()
  const timers = new Map()
  const now = () => ops.op_timer_now()
  const isObject = (value) => value !== null && typeof value === 'object'

  const missingTimer = (label) => emit('stderr', `Timer "${label}" does not exist`)
  const elapsed = (label, suffix) => emit('stdout', `${label}: ${now() - timers.get(String(label))}ms${suffix}`)

  const time = (label = 'default') => timers.set(String(label), now())
  const timeLog = (label = 'default', ...data) => {
    if (!timers.has(String(label))) return missingTimer(label)
    elapsed(label, data.length === 0 ? '' : ' ' + data.map(stringify).join(' '))
  }
  const timeEnd = (label = 'default') => {
    if (!timers.has(String(label))) return missingTimer(label)
    elapsed(label, '')
    timers.delete(String(label))
  }

  const count = (label = 'default') => {
    const key = String(label)
    const next = (counts.get(key) ?? 0) + 1
    counts.set(key, next)
    emit('stdout', `${key}: ${next}`)
  }
  const countReset = (label = 'default') => counts.set(String(label), 0)

  const assert = (condition, ...data) => {
    if (condition) return
    const detail = data.length === 0 ? '' : ': ' + data.map(stringify).join(' ')
    emit('stderr', `Assertion failed${detail}`)
  }

  const group = (...data) => {
    if (data.length > 0) write('stdout')(...data)
    indent++
  }
  const groupEnd = () => {
    if (indent > 0) indent--
  }

  const dir = (value) => emit('stdout', stringify(value))
  const dirxml = (...data) => emit('stdout', data.map(stringify).join(' '))

  const tableKeys = (values, columns) => {
    if (columns) return columns.map(String)
    if (values.length === 0 || !values.every(isObject)) return null
    return [...new Set(values.flatMap((value) => Object.keys(value)))]
  }
  const renderTable = (rows) => {
    const width = (row, column) => String(row[column] ?? '').length
    const sizes = rows[0].map((_, column) => Math.max(...rows.map((row) => width(row, column))))
    const cells = (row) => row.map((cell, column) => String(cell ?? '').padEnd(sizes[column])).join(' | ').trimEnd()
    return block(rows.map(cells))
  }
  const table = (data, columns) => {
    const entries = Array.isArray(data)
      ? data.map((value, index) => [String(index), value])
      : Object.entries(data ?? {})
    const keys = tableKeys(entries.map(([, value]) => value), columns)
    const header = ['(index)', ...(keys ?? ['Values'])]
    const row = ([index, value]) => [index, ...(keys ? keys.map((key) => stringify(value?.[key])) : [stringify(value)])]
    emit('stdout', renderTable([header, ...entries.map(row)]))
  }

  const trace = (...data) => {
    const head = 'Trace:' + (data.length === 0 ? '' : ' ' + data.map(stringify).join(' '))
    const frames = new Error().stack?.split('\n').slice(1).map((line) => line.trimEnd()) ?? []
    emit('stderr', block([head, ...frames]))
  }

  const clear = () => ops.op_core_print('stdout', '\x1b[2J\x1b[H')

  globalThis.console = {
    log: write("stdout"),
    info: write("stdout"),
    debug: write("stdout"),
    warn: write("stderr"),
    error: write("stderr"),
    assert,
    count,
    countReset,
    dir,
    dirxml,
    group,
    groupCollapsed: group,
    groupEnd,
    table,
    time,
    timeLog,
    timeEnd,
    trace,
    clear,
  };

  // --- timers ----------------------------------------------------------------
  const active = new Map();
  let nextId = 1;

  const pinTimer = (id) => {
    active.set(id, true);
    pins += 1;
  };
  const unpinTimer = (id) => {
    if (active.delete(id)) pins -= 1;
  };

  globalThis.setTimeout = (fn, ms = 0, ...args) => {
    const id = nextId++;
    pinTimer(id);
    const delay = Number(ms) > 0 ? Math.floor(Number(ms)) : 0;
    ops.op_core_timer_sleep(delay).then(() => {
      if (!active.has(id)) return;
      unpinTimer(id);
      fn(...args);
    });
    return id;
  };

  globalThis.clearTimeout = (id) => {
    unpinTimer(id);
  };

  globalThis.setInterval = (fn, ms = 0, ...args) => {
    const id = nextId++;
    pinTimer(id);
    const every = Number(ms) > 0 ? Math.floor(Number(ms)) : 0;
    const tick = () => {
      if (!active.has(id)) return;
      fn(...args);
      if (active.has(id)) ops.op_core_timer_sleep(every).then(tick);
    };
    ops.op_core_timer_sleep(every).then(tick);
    return id;
  };

  globalThis.clearInterval = (id) => {
    unpinTimer(id);
  };
})(globalThis);
