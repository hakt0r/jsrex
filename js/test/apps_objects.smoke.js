// Smoke test for the content-addressable object primitive and bundle lifecycle.
//
// The engine is not booted here: objects run against an in-memory cell and the
// version helpers against a mocked `core.op` filesystem. End-to-end routing
// through a real worker lives in the engine integration suite.

import { test, assert } from 'test:runner'
import { openApps } from '../rt/apps/manager.js'
import { openObjects } from '../rt/apps/objects.js'
import { resolve_route } from '../rt/apps/routing.js'
import { gc_versions, rollback, versions } from '../rt/apps/versions.js'

const bytes = (text) => new TextEncoder().encode(text)
const text = (value) => new TextDecoder().decode(value)
const the_error = (error) => error
const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

const create_cell = () => {
  const data = new Map()
  return {
    data,
    async get(key) {
      const value = data.get(String(key))
      return value == null ? null : new Uint8Array(value)
    },
    async put(key, value) {
      data.set(String(key), new Uint8Array(value))
    },
    async delete(key) {
      data.delete(String(key))
    },
    async scan(prefix) {
      const head = String(prefix)
      return [...data].filter(([key]) => key.startsWith(head)).map(([key, value]) => [bytes(key), value])
    },
    async commit() {
      return { seq: 1, cv: 1 }
    },
  }
}

const create_leased_cell = () => {
  const cell = create_cell()
  let lease = null
  let epoch = 0
  const verify = (current) => {
    if (lease !== null && current.owner === lease.owner && Number(current.epoch) === lease.epoch) return
    const error = new Error('not owner')
    error.code = 'PermissionDenied'
    throw error
  }
  cell.epoch = 0
  cell.lease = async ({ owner, ttl }) => {
    if (lease !== null && lease.owner !== owner) {
      const error = new Error('lease held')
      error.code = 'AlreadyExists'
      throw error
    }
    epoch += 1
    lease = { owner, epoch, ttl }
    cell.epoch = epoch
    return { ...lease }
  }
  cell.renew = async (current) => {
    verify(current)
    return { ...lease }
  }
  cell.release = async (current) => {
    verify(current)
    lease = null
  }
  cell.owner = async () => (lease === null ? null : { ...lease })
  cell.put_if = async (key, value, current) => {
    verify(current)
    cell.data.set(String(key), new Uint8Array(value))
  }
  cell.delete_if = async (key, current) => {
    verify(current)
    cell.data.delete(String(key))
  }
  cell.takeover = (owner) => {
    epoch += 1
    lease = { owner, epoch, ttl: 30_000 }
    cell.epoch = epoch
  }
  return cell
}

const request = (host, path, method = 'GET') => ({
  url: `http://${host}${path}`,
  method,
  headers: { get: (name) => (name === 'host' ? host : null) },
})

const record = (overrides = {}) => ({
  host: 'a.example',
  path: '/x',
  method: 'GET',
  created: 1,
  ttl: 0,
  ...overrides,
})

const route_state = () => ({ routes: new Map(), objects: { records: new Map() } })

const add_object = (state, hash, overrides) => {
  const entry = record({ hash, ...overrides })
  state.objects.records.set(hash, entry)
  return entry
}

const install_fs = (shape = 'string') => {
  const tree = new Map([
    ['/root', ['acme', 'notes']],
    ['/root/acme', ['v1', 'v2', 'v3']],
    ['/root/acme/v1', { is_dir: true, mtime: 1 }],
    ['/root/acme/v2', { is_dir: true, mtime: 2 }],
    ['/root/acme/v3', { is_dir: true, mtime: 3 }],
    ['/root/notes', []],
  ])
  const removed = []
  globalThis.core = {
    op(name, ...args) {
      if (name === 'op_core_asset_read') return null
      if (name === 'op_io_read_dir') {
        const value = tree.get(args[0])
        const names = Array.isArray(value) ? value : []
        if (shape === 'object') {
          const entries = names.map((entry) => ({ name: entry, path: `${args[0]}/${entry}`, kind: 'dir' }))
          return Promise.resolve(entries)
        }
        return Promise.resolve(names)
      }
      if (name === 'op_io_stat') {
        const value = tree.get(args[0])
        if (Array.isArray(value)) return Promise.resolve({ is_dir: true, mtime: 0 })
        return Promise.resolve(value ?? { is_dir: false, mtime: 0 })
      }
      if (name === 'op_io_remove') {
        removed.push(args[0])
        return Promise.resolve()
      }
      return Promise.reject(new Error(`mock core: unexpected op ${name}`))
    },
  }
  return removed
}


await test('put stores metadata and body, normalizing the record', async () => {
  const cell = create_cell()
  const objects = await openObjects({ cell })
  const stored = await objects.put({
    host: 'Example.COM:8080',
    path: 'a',
    method: 'get',
    headers: { 'Content-Type': 'text/plain' },
    body: 'hello',
    tag: 'first',
    ttl: 60,
  })
  assert.equal(stored.host, 'example.com')
  assert.equal(stored.path, '/a')
  assert.equal(stored.method, 'GET')
  assert.equal(stored.headers['content-type'], 'text/plain')
  assert.equal(stored.hash.length, 64)
  assert.equal(stored.size, 5)
  const fetched = await objects.get(stored.hash)
  assert.equal(text(fetched.body), 'hello')
  assert.equal(objects.list().length, 1)
})

await test('identical bodies dedupe to one blob under different routes', async () => {
  const cell = create_cell()
  const objects = await openObjects({ cell })
  const first = await objects.put({ host: 'a.example', path: '/one', body: 'same' })
  const second = await objects.put({ host: 'b.example', path: '/two', body: 'same' })
  assert.equal(first.hash, second.hash)
  assert.equal(objects.list().length, 2)
  assert.equal(objects.records.size, 2)
  const bodies = [...cell.data.keys()].filter((key) => key.startsWith('body:'))
  assert.equal(bodies.length, 1)
  assert.equal(bodies[0], `body:${first.hash}`)
  assert.equal((await objects.get({ host: 'a.example', path: '/one' })).path, '/one')
  assert.equal((await objects.get({ host: 'b.example', path: '/two' })).path, '/two')
  const state = { routes: new Map(), objects }
  assert.equal(resolve_route(state, request('a.example', '/one')).record.path, '/one')
  assert.equal(resolve_route(state, request('b.example', '/two')).record.path, '/two')
})

await test('delete keeps a shared body until the last route is gone', async () => {
  const cell = create_cell()
  const objects = await openObjects({ cell })
  await objects.put({ host: 'a.example', path: '/one', body: 'shared' })
  const second = await objects.put({ host: 'b.example', path: '/two', body: 'shared' })
  assert.deepEqual(await objects.delete({ host: 'a.example', path: '/one' }), { removed: 1 })
  assert.equal(objects.list().length, 1)
  assert.equal([...cell.data.keys()].filter((key) => key.startsWith('body:')).length, 1)
  assert.equal(text((await objects.get(second.hash)).body), 'shared')
  assert.deepEqual(await objects.delete({ hash: second.hash }), { removed: 1 })
  assert.equal([...cell.data.keys()].filter((key) => key.startsWith('body:')).length, 0)
})

await test('gc drops expired and temporary objects', async () => {
  const cell = create_cell()
  const objects = await openObjects({ cell })
  const expired = await objects.put({ host: 'a.example', path: '/old', body: 'old', ttl: 1 })
  await objects.put({ host: 'a.example', path: '/temp', body: 'temp', temporary: true })
  await objects.put({ host: 'a.example', path: '/keep', body: 'keep' })
  assert.equal(await objects.gc({ now: Date.now() + 5000 }), 2)
  assert.equal(await objects.get(expired.hash), null)
  assert.equal(objects.list().length, 1)
})

await test('purge removes every object carrying a tag', async () => {
  const cell = create_cell()
  const objects = await openObjects({ cell })
  await objects.put({ host: 'a.example', path: '/a', body: 'a', tag: 'release' })
  await objects.put({ host: 'a.example', path: '/b', body: 'b', tag: 'release' })
  await objects.put({ host: 'a.example', path: '/c', body: 'c', tag: 'other' })
  assert.deepEqual(await objects.purge({ tag: 'release' }), { removed: 2 })
  assert.deepEqual(objects.list().map((entry) => entry.path), ['/c'])
})

await test('routing prefers exact host, then longest wildcard, then *', async () => {
  const state = route_state()
  add_object(state, 'exact', { host: 'a.example', path: '/x' })
  add_object(state, 'wide', { host: '*.example', path: '/x' })
  add_object(state, 'narrow', { host: '*.a.example', path: '/x' })
  assert.equal(resolve_route(state, request('a.example', '/x')).record.host, 'a.example')
  assert.equal(resolve_route(state, request('b.a.example', '/x')).record.host, '*.a.example')
  assert.equal(resolve_route(state, request('b.example', '/x')).record.host, '*.example')
  add_object(state, 'all', { host: '*', path: '/x' })
  assert.equal(resolve_route(state, request('elsewhere.test', '/x')).record.host, '*')
})

await test('routing matches path and method and picks the newest record', async () => {
  const state = route_state()
  add_object(state, 'old', { created: 1 })
  add_object(state, 'new', { created: 2 })
  add_object(state, 'post', { created: 3, method: 'POST' })
  assert.equal(resolve_route(state, request('a.example', '/x')).record.hash, 'new')
  assert.equal(resolve_route(state, request('a.example', '/x', 'POST')).record.hash, 'post')
  assert.equal(resolve_route(state, request('a.example', '/missing')), null)
})

await test('expired objects fall through to a bundle route', async () => {
  const state = route_state()
  add_object(state, 'stale', { created: 1, ttl: 1 })
  const entry = { worker: { terminated: false } }
  state.routes.set('a.example', entry)
  const match = resolve_route(state, request('a.example', '/x'))
  assert.equal(match.kind, 'bundle')
  assert.equal(match.entry, entry)
})

await test('orphan body reclaim drops only aged, unreferenced bodies', async () => {
  const cell = create_cell()
  await cell.put('body:legacy', bytes('legacy'))
  await cell.put('body:orphan', bytes('orphan'))
  await cell.put('body-meta:orphan', bytes(JSON.stringify({ created: 1_000 })))
  const objects = await openObjects({ cell })
  const live = await objects.put({ host: 'a.example', path: '/live', body: 'live' })
  const report = await objects.reclaim({ ttl: 1, now: 3_000 })
  assert.deepEqual(report, { removed: 1 })
  assert.equal(await cell.get('body:orphan'), null)
  assert.notEqual(await cell.get('body:legacy'), null)
  assert.notEqual(await objects.body(live.hash), null)
})

await test('a leased app table exposes ownership and fences removals', async () => {
  const cell = create_leased_cell()
  const apps = await openApps({ cell, lease: { owner: 'node-a', ttl: 60_000, renewInterval: 600_000 } })
  assert.equal(apps.leased, true)
  assert.equal(apps.fenced, true)
  assert.equal(apps.owner, 'node-a')
  assert.equal(apps.epoch, 1)
  await apps.remove('a.example')
  assert.equal((await cell.owner()).owner, 'node-a')
  await apps.renewLease()
  await apps.close()
  assert.equal(apps.leased, false)
  assert.equal(await cell.owner(), null)
})

await test('a stale owner is fenced out and reports lease loss', async () => {
  const cell = create_leased_cell()
  const lost = []
  const apps = await openApps({
    cell,
    lease: { owner: 'node-a', ttl: 60_000, renewInterval: 600_000 },
    onLeaseLost: (error) => lost.push(error),
  })
  cell.takeover('node-b')
  const failure = await apps.remove('a.example').catch(the_error)
  assert.ok(failure instanceof Error)
  assert.equal(apps.leased, false)
  assert.equal(apps.owner, null)
  await tick()
  assert.equal(lost.length, 1)
  assert.equal((await cell.owner()).owner, 'node-b')
  await apps.close()
})

await test('gc serializes concurrent calls and reports through onGc', async () => {
  const cell = create_cell()
  const reports = []
  const apps = await openApps({ cell, onGc: (report) => reports.push(report) })
  await Promise.all([apps.gc(), apps.gc()])
  assert.equal(reports.length, 2)
  assert.deepEqual(reports[0], { objects: 0, versions: 0 })
  await apps.close()
})

await test('versions lists staged directories newest first', async () => {
  install_fs()
  const state = { root: '/root', routes: new Map() }
  const entries = await versions(state, 'acme')
  assert.deepEqual(entries.map((entry) => entry.version), ['v3', 'v2', 'v1'])
  assert.equal(entries[0].dir, '/root/acme/v3')
})

await test('versions and gc accept object-shaped directory entries', async () => {
  const removed = install_fs('object')
  const state = { root: '/root', routes: new Map([['acme', { version: 'v2' }]]) }
  const entries = await versions(state, 'acme')
  assert.deepEqual(entries.map((entry) => entry.version), ['v3', 'v2', 'v1'])
  assert.equal(entries[0].dir, '/root/acme/v3')
  assert.equal(await gc_versions(state, { keep: 1 }), 1)
  assert.deepEqual(removed, ['/root/acme/v1'])
})

await test('rollback pushes the version older than the active one', async () => {
  install_fs()
  const pushed = []
  const state = {
    root: '/root',
    routes: new Map([['acme', { version: 'v2', entry: 'index.js' }]]),
    push: (record) => {
      pushed.push(record)
      return record
    },
  }
  const record = await rollback(state, 'acme')
  assert.equal(record.version, 'v1')
  assert.equal(record.dir, '/root/acme/v1')
  assert.equal(record.entry, 'index.js')
  assert.equal(pushed.length, 1)
})

await test('gc keeps the newest N versions and the active one', async () => {
  const removed = install_fs()
  const state = { root: '/root', routes: new Map([['acme', { version: 'v2' }]]) }
  assert.equal(await gc_versions(state, { keep: 1 }), 1)
  assert.deepEqual(removed, ['/root/acme/v1'])
})
