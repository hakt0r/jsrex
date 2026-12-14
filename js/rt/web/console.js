// Console global installed by the bootstrap fragment in `engine/boot.rs`.
((globalThis) => {
  const ops = Deno.core.ops;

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
})(globalThis);
