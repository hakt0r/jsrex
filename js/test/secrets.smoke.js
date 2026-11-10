import { test, assert } from 'test:runner'
import { run } from '../rt/cli/secrets.js'


const fake = (initial = {}) => {
  const keys = new Map(Object.entries(initial))
  const calls = []
  return {
    calls,
    info: async () => ({
      provider: 'plaintext',
      plugins: ['systemd/user', 'systemd/system', 'desktop', 'file', 'plaintext'],
      count: keys.size,
      dir: '/state/jsrex',
    }),
    list: async ({ decrypt }) =>
      [...keys].map(([name, value]) => ({ name, value: decrypt ? value : '***' })),
    get: async (name) => (keys.has(name) ? keys.get(name) : null),
    set: async (name, value) => {
      keys.set(name, value)
    },
    remove: async (name) => keys.delete(name),
    migrate: async (target) => {
      calls.push(target)
    },
  }
}

const execute = async (options, store, readFile = null) => {
  const lines = []
  const deps = { print: (line) => lines.push(line), secrets: store }
  if (readFile) deps.readFile = readFile
  const result = await run(options, deps)
  return { result, lines }
}

const text = (lines) => lines.join('\n')

await test('info prints the provider, plugins, count and directory', async () => {
  const store = fake({ a: '1' })
  const { result, lines } = await execute({ verb: 'info' }, store)
  assert.equal(result.ok, true)
  assert.match(text(lines), /provider plaintext/)
  assert.match(text(lines), /plugins {2}systemd\/user/)
  assert.match(text(lines), /count {4}1/)
  assert.match(text(lines), /dir {6}\/state\/jsrex/)
})

await test('info --json emits the record', async () => {
  const { lines } = await execute({ verb: 'info', json: true }, fake())
  const record = JSON.parse(lines[0])
  assert.equal(record.provider, 'plaintext')
  assert.equal(record.count, 0)
})

await test('list masks by default and decrypts on request', async () => {
  const store = fake({ a: 'one' })
  const masked = await execute({ verb: 'list' }, store)
  assert.equal(text(masked.lines), 'a ***')
  const plain = await execute({ verb: 'list', decrypt: true }, store)
  assert.equal(text(plain.lines), 'a one')
})

await test('list --json emits rows', async () => {
  const { lines } = await execute({ verb: 'list', json: true }, fake({ a: 'one' }))
  assert.deepEqual(JSON.parse(lines[0]), [{ name: 'a', value: '***' }])
})

await test('get prints the raw value and fails when missing', async () => {
  const found = await execute({ verb: 'get', key: 'a' }, fake({ a: 'one' }))
  assert.equal(found.result.ok, true)
  assert.equal(text(found.lines), 'one')
  const missing = await execute({ verb: 'get', key: 'nope' }, fake())
  assert.equal(missing.result.ok, false)
  assert.match(text(missing.lines), /no secret nope/)
})

await test('set stores the value silently', async () => {
  const store = fake()
  const { result, lines } = await execute({ verb: 'set', key: 'a', value: 'one' }, store)
  assert.equal(result.ok, true)
  assert.equal(lines.length, 0)
  assert.equal(await store.get('a'), 'one')
})

await test('set reads stdin for "-", stripping one newline', async () => {
  const store = fake()
  const read = async (path, options) => {
    assert.equal(path, '/dev/stdin')
    assert.equal(options.encoding, 'utf8')
    return 'secret\n'
  }
  const { result } = await execute({ verb: 'set', key: 'a', value: '-' }, store, read)
  assert.equal(result.ok, true)
  assert.equal(await store.get('a'), 'secret')
})

await test('set reads --file', async () => {
  const store = fake()
  const read = async (path) => {
    assert.equal(path, '/tmp/token')
    return 'from-file\n'
  }
  const { result } = await execute({ verb: 'set', key: 'a', file: '/tmp/token' }, store, read)
  assert.equal(result.ok, true)
  assert.equal(await store.get('a'), 'from-file')
})

await test('set without a value fails', async () => {
  const { result } = await execute({ verb: 'set', key: 'a' }, fake())
  assert.equal(result.ok, false)
})

await test('remove deletes and reports a missing key', async () => {
  const store = fake({ a: 'one' })
  const removed = await execute({ verb: 'remove', key: 'a' }, store)
  assert.equal(removed.result.ok, true)
  assert.equal(text(removed.lines), 'removed a')
  const missing = await execute({ verb: 'rm', key: 'a' }, store)
  assert.equal(missing.result.ok, false)
})

await test('migrate forwards the target scope', async () => {
  const store = fake()
  const { result, lines } = await execute({ verb: 'migrate', key: 'file' }, store)
  assert.equal(result.ok, true)
  assert.deepEqual(store.calls, ['file'])
  assert.equal(text(lines), 'migrated secrets to file')
})

await test('unknown verbs fail', async () => {
  const { result } = await execute({ verb: 'frobnicate' }, fake())
  assert.equal(result.ok, false)
})
