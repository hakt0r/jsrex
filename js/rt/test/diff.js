// Value inspection and line diffing for assertion messages.
//
// The output shape is Jest's: a `- Expected` / `+ Received` block with a
// line-level diff, or a single `Expected`/`Received` pair for primitives.

const MAX_DEPTH = 8

const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/

const entriesOf = (value) => {
  if (value instanceof Map) return [...value.entries()].map(([key, item]) => [inspect(key), item])
  if (value instanceof Set) return [...value.values()].map((item, index) => [String(index), item])
  return Object.keys(value).map((key) => [key, value[key]])
}

const constructorName = (value) => {
  const name = value?.constructor?.name
  return name && name !== 'Object' ? name : 'Object'
}

const quote = (key) => (IDENTIFIER.test(key) ? key : JSON.stringify(key))

const primitive = (value) => {
  if (value === undefined) return 'undefined'
  if (typeof value === 'number' && Object.is(value, -0)) return '-0'
  if (typeof value === 'bigint') return `${value}n`
  if (typeof value === 'symbol') return value.toString()
  if (typeof value === 'function') return `[Function ${value.name || 'anonymous'}]`
  if (typeof value === 'string') return JSON.stringify(value)
  return String(value)
}

const inspectInner = (value, depth, seen) => {
  if (value === null) return 'null'
  if (typeof value !== 'object' && typeof value !== 'function') return primitive(value)
  if (typeof value === 'function') return primitive(value)
  if (seen.has(value)) return '[Circular]'
  if (depth > MAX_DEPTH) return '…'
  if (value instanceof Date) return `Date(${value.toISOString()})`
  if (value instanceof RegExp) return value.toString()
  if (value instanceof Error) return `${value.name}(${JSON.stringify(value.message)})`
  if (value instanceof Map) return `Map(${value.size})`
  if (value instanceof Set) return `Set(${value.size})`
  if (ArrayBuffer.isView(value)) return `${value.constructor.name}(${value.length})`
  if (value instanceof ArrayBuffer) return `ArrayBuffer(${value.byteLength})`

  seen.add(value)
  const indent = '  '.repeat(depth + 1)
  const closing = '  '.repeat(depth)
  if (Array.isArray(value)) {
    if (value.length === 0) {
      seen.delete(value)
      return '[]'
    }
    const items = value.map((item) => `${indent}${inspectInner(item, depth + 1, seen)}`)
    seen.delete(value)
    return `[\n${items.join(',\n')}\n${closing}]`
  }
  const entries = entriesOf(value)
  if (entries.length === 0) {
    seen.delete(value)
    return `${constructorName(value)} {}`
  }
  const items = entries.map(
    ([key, item]) => `${indent}${quote(key)}: ${inspectInner(item, depth + 1, seen)}`,
  )
  seen.delete(value)
  return `${constructorName(value)} {\n${items.join(',\n')}\n${closing}}`
}

export const inspect = (value) => inspectInner(value, 0, new WeakSet())

const lines = (value) => inspect(value).split('\n')

const lcsTable = (left, right) => {
  const table = Array.from({ length: left.length + 1 }, () => new Uint32Array(right.length + 1))
  for (let i = left.length - 1; i >= 0; i -= 1) {
    for (let j = right.length - 1; j >= 0; j -= 1) {
      table[i][j] =
        left[i] === right[j]
          ? table[i + 1][j + 1] + 1
          : Math.max(table[i + 1][j], table[i][j + 1])
    }
  }
  return table
}

const unified = (expected, received) => {
  const a = lines(expected)
  const b = lines(received)
  if (expected === received) return a.map((line) => `  ${line}`).join('\n')
  const table = lcsTable(a, b)
  const out = []
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      out.push(`  ${a[i]}`)
      i += 1
      j += 1
    } else if (table[i + 1][j] >= table[i][j + 1]) {
      out.push(`- ${a[i]}`)
      i += 1
    } else {
      out.push(`+ ${b[j]}`)
      j += 1
    }
  }
  while (i < a.length) {
    out.push(`- ${a[i]}`)
    i += 1
  }
  while (j < b.length) {
    out.push(`+ ${b[j]}`)
    j += 1
  }
  return out.join('\n')
}

export const diff = (expected, received) => {
  const expectedText = inspect(expected)
  const receivedText = inspect(received)
  if (expectedText === receivedText) return ''
  if (!expectedText.includes('\n') && !receivedText.includes('\n')) {
    return `Expected: ${expectedText}\nReceived: ${receivedText}`
  }
  return `- Expected\n+ Received\n\n${unified(expected, received)}`
}
