import { test, assert } from 'test:runner'
import { validate_graph } from '../rt/cloud/schema.js'
import { plan_buckets } from '../rt/cloud/plan.js'
import { explain_bucket } from '../rt/cloud/explain.js'

const stamp = { at: '2026-10-28T00:00:00Z', by: 'anx' }
const record = (kind, name, spec) => ({ kind, name, revision: 1, pinned: false, updated: stamp, spec })

const NODE = record('node', 'node1', {
  tags: ['@web', '@pr'],
  addrs: { v4: '203.0.113.10', v6: '2001:db8::1' },
})
const ZONE = record('zone', 'hazel.example', { managed: 'cloud' })
const APP = record('app', 'store', {
  hosts: { '@pr': ['storage.hazel.example', 'nodes.hazel.example'] },
  enabled: true,
  access: {
    public: false,
    grants: [{ tag: '@store:reader', label: 'Store reader' }],
    require: { any: ['@store:reader'], all: [] },
  },
})
const ALPHA = record('bucket', 'alpha', {
  host: 'storage.hazel.example',
  enabled: true,
  immutable: false,
  list: false,
  maxBytes: 100,
  maxObjects: 5,
  ttl: 60,
  access: { public: true },
})
const ZETA = record('bucket', 'zeta', {
  host: 'nodes.hazel.example',
  source: 'storage.hazel.example',
  hosts: ['storage.hazel.example', 'nodes.hazel.example'],
  cache: { maxBytes: 2048, maxObjects: 20, ttl: 120 },
  access: { public: false, require: { any: ['@store:reader'], all: [] } },
})

const base_graph = () => [NODE, ZONE, APP, ALPHA, ZETA]

await test('plan_buckets sorts by name and derives the source, hosts and cache bounds', () => {
  const rows = plan_buckets(base_graph())
  assert.deepEqual(rows.map((row) => row.bucket), ['alpha', 'zeta'])
  assert.deepEqual(rows[0], {
    bucket: 'alpha',
    host: 'storage.hazel.example',
    source: 'storage.hazel.example',
    root: null,
    hosts: ['storage.hazel.example'],
    public: true,
    list: false,
    immutable: false,
    maxBytes: 100,
    maxObjects: 5,
    ttl: 60,
    cache: { maxBytes: 0, maxObjects: 0, ttl: 0 },
    require: { any: [], all: [] },
  })
  assert.deepEqual(rows[1], {
    bucket: 'zeta',
    host: 'nodes.hazel.example',
    source: 'storage.hazel.example',
    root: null,
    hosts: ['storage.hazel.example', 'nodes.hazel.example'],
    public: false,
    list: true,
    immutable: true,
    maxBytes: 0,
    maxObjects: 0,
    ttl: 0,
    cache: { maxBytes: 2048, maxObjects: 20, ttl: 120 },
    require: { any: ['@store:reader'], all: [] },
  })
})

await test('a cache host names its source and serves both hosts', () => {
  const zeta = plan_buckets(base_graph()).find((row) => row.bucket === 'zeta')
  assert.equal(zeta.host, 'nodes.hazel.example')
  assert.equal(zeta.source, 'storage.hazel.example')
  assert.deepEqual(zeta.hosts, ['storage.hazel.example', 'nodes.hazel.example'])
})

await test('plan_buckets carries an absolute root and defaults it to null', () => {
  const movies = record('bucket', 'movies', {
    host: 'storage.hazel.example',
    root: '/storage/Movies',
    access: { public: true },
  })
  const rows = plan_buckets([...base_graph(), movies])
  assert.equal(rows.find((row) => row.bucket === 'movies').root, '/storage/Movies')
  assert.equal(rows.find((row) => row.bucket === 'alpha').root, null)
})

await test('the graph rejects bucket hosts that belong to another app', () => {
  const other = record('app', 'other', { hosts: { '@pr': ['media.hazel.example'] }, access: { public: true } })
  const cross = record('bucket', 'cross', {
    host: 'media.hazel.example',
    source: 'storage.hazel.example',
    hosts: ['media.hazel.example', 'storage.hazel.example'],
  })
  const result = validate_graph([...base_graph(), other, cross])
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message === 'bucket hosts must belong to one app'))
})

await test('explain_bucket joins the row, app, DNS, certs and both gate rows', () => {
  const view = explain_bucket(base_graph(), 'zeta')
  assert.equal(view.bucket, 'zeta')
  assert.equal(view.row.bucket, 'zeta')
  assert.deepEqual(view.app, { name: 'store', host: 'nodes.hazel.example', hosts: ['storage.hazel.example', 'nodes.hazel.example'] })
  assert.match(view.dns.text, /^= storage\.hazel\.example:203\.0\.113\.10:43200$/m)
  assert.match(view.dns.text, /^= nodes\.hazel\.example:203\.0\.113\.10:43200$/m)
  assert.deepEqual(view.certs, [])
  assert.deepEqual(view.gate.hosts.map((entry) => entry.host), ['nodes.hazel.example', 'storage.hazel.example'])
  assert.deepEqual(view.gate.bucket, { public: false, require: { any: ['@store:reader'], all: [] } })
})

await test('explain_bucket returns an empty view for an unknown bucket', () => {
  assert.deepEqual(explain_bucket(base_graph(), 'missing'), {
    bucket: 'missing',
    row: null,
    app: null,
    dns: { lines: [], text: '' },
    certs: [],
    gate: null,
  })
})
