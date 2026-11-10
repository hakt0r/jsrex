import { test, assert, afterAll } from 'test:runner'
import { mkdir, remove, writeFile } from '../rt/io.js'
import { createCertStore } from '../rt/deploy/certs.js'

const join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const temp_dir = async (stem) => {
  const path = join('/tmp', `jsrex-certs-${stem}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`)
  await mkdir(path)
  return path
}

const dir = await temp_dir('main')
const write = (name, text) => writeFile(join(dir, name), text)
const write_in = (base, name, text) => writeFile(join(base, name), text)

const fake_server = () => {
  const applied = []
  return {
    applied,
    setIdentities(identities) {
      applied.push(identities)
      return identities
    },
  }
}

const last = (server) => server.applied.at(-1)
const hosts = (identities) => identities.map((identity) => identity.names[0])


await write('a.example.pem', 'CERT-A-1')
await write('a.example.key', 'KEY-A')
await write('_wildcard.example.com.pem', 'CERT-W')
await write('_wildcard.example.com.key', 'KEY-W')
await write('crt.example.crt', 'CERT-CRT')
await write('crt.example.key', 'KEY-CRT')

await test('attach applies the current (empty) set', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  assert.equal(store.attach(server), store)
  assert.deepEqual(last(server), [])
})

await test('bind lowercases the host, reads PEM and installs it', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  store.attach(server)
  const result = await store.bind('A.Example.')
  assert.deepEqual(result, { host: 'a.example', bound: true })
  assert.deepEqual(store.list(), ['a.example'])
  assert.deepEqual(store.identities(), [{ names: ['a.example'], cert: 'CERT-A-1', key: 'KEY-A' }])
  assert.deepEqual(last(server), store.identities())
})

await test('wildcard hosts map to the _wildcard file stem', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  store.attach(server)
  assert.deepEqual(await store.bind('*.example.com'), { host: '*.example.com', bound: true })
  assert.equal(store.identities()[0].cert, 'CERT-W')
})

await test('a host covered by a wildcard file binds the wildcard identity', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  store.attach(server)
  assert.deepEqual(await store.bind('app.example.com'), { host: 'app.example.com', bound: true })
  assert.equal(store.identities()[0].cert, 'CERT-W')
  assert.deepEqual(last(server)[0].names, ['*.example.com'])
})

await test('bind accepts a host already covered by a synced wildcard', async () => {
  const store = createCertStore({ dir })
  await store.sync()
  assert.deepEqual(await store.bind('deep.example.com'), { host: 'deep.example.com', bound: true })
})

await test('a .crt certificate is accepted', async () => {
  const store = createCertStore({ dir })
  await store.bind('crt.example')
  assert.equal(store.identities()[0].cert, 'CERT-CRT')
})

await test('a missing certificate calls onError and binds nothing', async () => {
  const server = fake_server()
  const errors = []
  const store = createCertStore({ dir, onError: (error) => errors.push(error) })
  store.attach(server)
  const result = await store.bind('missing.example')
  assert.deepEqual(result, { host: 'missing.example', bound: false })
  assert.equal(errors.length, 1)
  assert.match(errors[0].message, /missing\.example\.pem/)
  assert.deepEqual(store.list(), [])
  assert.deepEqual(last(server), [])
})

await test('strict mode throws for a missing certificate', async () => {
  const store = createCertStore({ dir, strict: true })
  const error = await store.bind('missing.example').catch((e) => e)
  assert.ok(error instanceof Error)
  assert.match(error.message, /missing\.example\.key/)
})

await test('unbind removes a host and re-applies the set', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  store.attach(server)
  await store.bind('a.example')
  await store.bind('crt.example')
  assert.deepEqual(await store.unbind('a.example'), { host: 'a.example', bound: false })
  assert.deepEqual(store.list(), ['crt.example'])
  assert.deepEqual(hosts(last(server)), ['crt.example'])
})

await test('reload re-reads file-backed certificates', async () => {
  const server = fake_server()
  const store = createCertStore({ dir })
  store.attach(server)
  await store.bind('a.example')
  await write('a.example.pem', 'CERT-A-2')
  const result = await store.reload()
  assert.deepEqual(result, { reloaded: true, hosts: ['a.example'], failed: [] })
  assert.equal(store.identities()[0].cert, 'CERT-A-2')
  assert.equal(last(server)[0].cert, 'CERT-A-2')
})

await test('a failed non-strict reload keeps the previous identity', async () => {
  const server = fake_server()
  const errors = []
  const store = createCertStore({ dir, onError: (error) => errors.push(error) })
  store.attach(server)
  await store.bind('a.example')
  await remove(join(dir, 'a.example.pem'))
  const result = await store.reload()
  assert.deepEqual(result, { reloaded: false, hosts: ['a.example'], failed: ['a.example'] })
  assert.equal(store.identities()[0].cert, 'CERT-A-2')
  assert.equal(errors.length, 1)
})

await test('a failed strict reload leaves the set untouched', async () => {
  await write('a.example.pem', 'CERT-A-2')
  const store = createCertStore({ dir, strict: true })
  await store.bind('a.example')
  await remove(join(dir, 'a.example.pem'))
  const error = await store.reload().catch((e) => e)
  assert.ok(error instanceof Error)
  assert.equal(store.identities()[0].cert, 'CERT-A-2')
})

await test('the default identity stays separate from per-host identities', async () => {
  const store = createCertStore({ dir, default: { cert: 'DEFAULT-CERT', key: 'DEFAULT-KEY' } })
  await store.bind('crt.example')
  assert.deepEqual(store.default(), { cert: 'DEFAULT-CERT', key: 'DEFAULT-KEY' })
  assert.deepEqual(hosts(store.identities()), ['crt.example'])
})

await test('hostPattern rejects a host without touching the filesystem', async () => {
  const store = createCertStore({ dir, hostPattern: /^app\./ })
  const result = await store.bind('elsewhere.example')
  assert.deepEqual(result, { host: 'elsewhere.example', bound: false })
  assert.deepEqual(store.list(), [])
})

await test('sync discovers the directory and maps wildcards', async () => {
  const sync_dir = await temp_dir('sync')
  await write_in(sync_dir, 'one.example.pem', 'ONE')
  await write_in(sync_dir, 'one.example.key', 'ONE-K')
  await write_in(sync_dir, '_wildcard.example.com.pem', 'WILD')
  await write_in(sync_dir, '_wildcard.example.com.key', 'WILD-K')
  const server = fake_server()
  const store = createCertStore({ dir: sync_dir })
  store.attach(server)
  const result = await store.sync()
  assert.deepEqual(result.added.sort(), ['*.example.com', 'one.example'])
  assert.deepEqual(hosts(last(server)).sort(), ['*.example.com', 'one.example'])
  await write_in(sync_dir, 'two.example.pem', 'TWO')
  await write_in(sync_dir, 'two.example.key', 'TWO-K')
  assert.deepEqual((await store.sync()).added, ['two.example'])
  await remove(join(sync_dir, 'one.example.pem'))
  assert.deepEqual((await store.sync()).removed, ['one.example'])
  await remove(join(sync_dir, 'two.example.pem'))
  const kept = await store.sync({ prune: false })
  assert.deepEqual(kept.removed, [])
  assert.ok(store.list().includes('two.example'))
  await remove(sync_dir, { recursive: true })
})

afterAll(async () => {
  await remove(dir, { recursive: true })
})
