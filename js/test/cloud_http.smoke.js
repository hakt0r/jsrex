import { test, assert } from 'test:runner'
import { generateDeployKey, signDeployToken } from '../rt/deploy/auth.js'
import { createCloudHandler } from '../rt/cloud/http.js'
import { memoryStore } from '../rt/cloud/store.js'

const { privateJwk, publicJwk } = await generateDeployKey()

const READ = ['cloud:read', 'cloud:write']
const HOST_ONLY = ['union.hazel.example']
const HOST = 'https://node.example'

const mint = (scope) => signDeployToken({ privateJwk, scope, ttl: 600 })

const record = (kind, name, spec) => ({
  kind,
  name,
  revision: 1,
  pinned: false,
  updated: { at: '2026-10-22T16:00:00Z', by: 'test' },
  spec,
})

const node = () =>
  record('node', 'node1', {
    tags: ['@web', '@dns', '@pr'],
    addrs: { v4: '203.0.113.10', v6: '2001:db8::1' },
    rdns: 'ns1.infra.example',
    url: 'https://hazel.example',
  })

const app = () =>
  record('app', 'union', {
    tags: ['@book'],
    hosts: { '@pr': ['union.hazel.example'], '@dv': ['union.dv.hazel.example'] },
    entry: 'index.js',
    zone: 'hazel.example',
    cert: 'auto',
    dns: 'address',
    enabled: true,
    access: {
      public: false,
      grants: [{ tag: '@union:reader', label: 'Union reader', description: 'Read Union for our Kids' }],
      require: { any: ['@union:reader'], all: [] },
    },
  })

const zone = () =>
  record('zone', 'hazel.example', {
    managed: 'cloud',
    headTtl: 300,
    soa: { mname: 'ns1.infra.example', rname: 'hostmaster.hazel.example', serial: 6, refresh: 3600, retry: 600, expire: 86400, minimum: 60 },
    ns: ['ns1.infra.example', 'ns2.infra.example'],
    mail: { exchange: 'mail.hazel.example', preference: 10, ttl: 43200 },
    acme: { primary: 'hazel.example', ttl: 300 },
    records: [],
  })

const cert = () => record('cert', 'cloud-wildcard', { challenge: 'dns', auto: ['hazel.example'], domains: [] })

const gateway = () =>
  record('gateway', 'main', {
    fallback: 'hazel.example',
    proxies: [{ host: 'mail.hazel.example', target: 'http://127.0.0.1:9080' }],
    acme: { http: 80, webroot: '/var/www/jsrex/acme' },
  })

const base_graph = () => [node(), app(), zone(), cert(), gateway()]

const handler_of = (store, apps = null) => createCloudHandler({ store, keys: [publicJwk], apps })

const call = (handler, path, options = {}) => {
  const headers = {}
  if (options.token) headers.authorization = 'Bearer ' + options.token
  Object.assign(headers, options.headers)
  if (options.body !== undefined) headers['content-type'] = 'application/json'
  const request = new Request(HOST + path, {
    method: options.method ?? 'GET',
    headers,
    body: options.body === undefined ? undefined : JSON.stringify(options.body),
  })
  return handler(request)
}

const put = (handler, kind, name, spec, token, extra = {}) =>
  call(handler, `/_cloud/record/${kind}/${name}`, { method: 'PUT', token, body: spec, ...extra })

const put_graph = (handler, kind, name, spec, token) =>
  put(handler, kind, name, spec.spec ?? spec, token)


await test('a request without a token is 401', async () => {
  const response = await call(handler_of(memoryStore()), '/_cloud/graph')
  assert.equal(response.status, 401)
})

await test('a host-only scope cannot read the graph', async () => {
  const token = await mint(HOST_ONLY)
  const response = await call(handler_of(memoryStore()), '/_cloud/graph', { token })
  assert.equal(response.status, 403)
})

await test('a put stores the record and bumps the graph revision', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  const response = await put(handler, 'app', 'union', app().spec, token, { headers: { 'if-revision': '0' } })
  assert.equal(response.status, 201)
  assert.equal(response.headers.get('x-cloud-revision'), '1')
  const stored = await response.json()
  assert.equal(stored.revision, 1)
  const graph = await (await call(handler, '/_cloud/graph', { token })).json()
  assert.equal(graph.revision, 1)
  assert.deepEqual(graph.records.map((entry) => `${entry.kind}/${entry.name}`), ['app/union'])
})

await test('two concurrent puts at the same revision yield one 201 and one 409', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  const spec = app().spec
  const [left, right] = await Promise.all([
    put(handler, 'app', 'union', spec, token, { headers: { 'if-revision': '0' } }),
    put(handler, 'app', 'union', spec, token, { headers: { 'if-revision': '0' } }),
  ])
  assert.deepEqual([left.status, right.status].sort(), [201, 409])
})

await test('an invalid record is 422 with the first error path', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  const response = await put(handler, 'app', 'bad', { hosts: { '@prod': ['bad.example'] } }, token)
  assert.equal(response.status, 422)
  const body = await response.json()
  assert.equal(body.error, 'validation')
  assert.equal(body.path, 'spec.hosts.@prod')
})

await test('export then import round-trips the records', async () => {
  const token = await mint(READ)
  const source = handler_of(memoryStore())
  for (const entry of base_graph()) {
    const response = await put_graph(source, entry.kind, entry.name, entry, token)
    assert.equal(response.status, 201)
  }
  const first = await (await call(source, '/_cloud/export', { token })).json()
  assert.equal(first.format, 'jsrex.cloud/v1')

  const target = handler_of(memoryStore())
  const imported = await call(target, '/_cloud/graph?replace=1', { method: 'PUT', token, body: first })
  assert.equal(imported.status, 200)
  const second = await (await call(target, '/_cloud/export', { token })).json()
  assert.equal(second.revision, first.revision)
  assert.deepEqual(second.records, first.records)
})

await test('hosts materialises only the scopes a node carries', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  assert.equal((await put_graph(handler, 'node', 'node1', node(), token)).status, 201)
  assert.equal((await put_graph(handler, 'app', 'union', app(), token)).status, 201)
  const hosts = await (await call(handler, '/_cloud/hosts', { token })).json()
  assert.deepEqual(hosts, [{ host: 'union.hazel.example', app: 'union', scope: '@pr' }])
})

await test('plan returns the compiled DNS text', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  assert.equal((await put_graph(handler, 'node', 'node1', node(), token)).status, 201)
  assert.equal((await put_graph(handler, 'app', 'union', app(), token)).status, 201)
  assert.equal((await put_graph(handler, 'zone', 'hazel.example', zone(), token)).status, 201)
  const plan = await (await call(handler, '/_cloud/plan', { token })).json()
  assert.match(plan.dns, /^= union\.hazel\.example:203\.0\.113\.10:43200$/m)
  assert.match(plan.dns, /^\. hazel\.example:ns1\.infra\.example:hostmaster\.hazel\.example:6:3600:600:86400:60$/m)
})

await test('status reports pending routes against the live app table', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore(), { list: () => [{ host: 'old.hazel.example' }] })
  assert.equal((await put_graph(handler, 'node', 'node1', node(), token)).status, 201)
  assert.equal((await put_graph(handler, 'app', 'union', app(), token)).status, 201)
  const status = await (await call(handler, '/_cloud/status', { token })).json()
  assert.deepEqual(status.routes.pending, ['union.hazel.example'])
  assert.deepEqual(status.routes.undeclared, ['old.hazel.example'])
  assert.equal(status.routes.ok, 0)
})

await test('explain resolves a host through the graph', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  for (const entry of base_graph()) assert.equal((await put_graph(handler, entry.kind, entry.name, entry, token)).status, 201)
  const view = await (await call(handler, '/_cloud/explain?host=union.hazel.example', { token })).json()
  assert.equal(view.route.app, 'union')
  assert.equal(view.gate.require.any[0], '@union:reader')
  assert.match(view.dns.text, /^= union\.hazel\.example:203\.0\.113\.10:43200$/m)
})

await test('apply is 501 without an orchestrator', async () => {
  const token = await mint(READ)
  assert.equal((await call(handler_of(memoryStore()), '/_cloud/apply', { method: 'POST', token, body: {} })).status, 501)
})

await test('apply requires every step scope and passes the report through', async () => {
  const apply = async (options) => ({ ok: true, only: options.only, dryRun: options.dryRun })
  const handler = createCloudHandler({ store: memoryStore(), keys: [publicJwk], apply })
  const narrow = await mint(READ)
  assert.equal((await call(handler, '/_cloud/apply', { method: 'POST', token: narrow, body: {} })).status, 403)
  const wide = await mint(['*'])
  const response = await call(handler, '/_cloud/apply', { method: 'POST', token: wide, body: { only: ['dns'], dryRun: true } })
  assert.equal(response.status, 200)
  assert.deepEqual(await response.json(), { ok: true, only: ['dns'], dryRun: true })
})

await test('a zone record is set and a derived one is refused', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  for (const entry of base_graph()) assert.equal((await put_graph(handler, entry.kind, entry.name, entry, token)).status, 201)
  const added = await call(handler, '/_cloud/zone/hazel.example/record', {
    method: 'PUT',
    token,
    body: { owner: 'custom.hazel.example', type: 'TXT', value: 'hi', ttl: 600 },
  })
  assert.equal(added.status, 200)
  const derived = await call(handler, '/_cloud/zone/hazel.example/record', {
    method: 'PUT',
    token,
    body: { owner: 'hazel.example', type: 'A', value: '10.0.0.9' },
  })
  assert.equal(derived.status, 422)
  assert.equal((await derived.json()).error, 'derived')
  const removed = await call(handler, '/_cloud/zone/hazel.example/record?owner=custom.hazel.example&type=TXT', { method: 'DELETE', token })
  assert.equal(removed.status, 200)
  const zone = await (await call(handler, '/_cloud/record/zone/hazel.example', { token })).json()
  assert.deepEqual(zone.spec.records, [])
})

await test('a malformed body is 400 and a missing record is 404', async () => {
  const token = await mint(READ)
  const handler = handler_of(memoryStore())
  const malformed = await handler(
    new Request(HOST + '/_cloud/record/app/union', {
      method: 'PUT',
      headers: { authorization: 'Bearer ' + token, 'content-type': 'application/json' },
      body: '{not json',
    }),
  )
  assert.equal(malformed.status, 400)
  assert.equal((await call(handler, '/_cloud/record/app/nope', { token })).status, 404)
})
