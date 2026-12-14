import { test, assert } from 'test:runner'
import {
  apps_catalog_of,
  catalog_of,
  find_record,
  is_capability,
  is_fqdn,
  is_tag,
  is_wildcard,
  materialise,
  record_key,
  validate_graph,
  validate_record,
} from '../rt/cloud/schema.js'
import {
  app_record,
  app_spec,
  base_graph,
  cert_record,
  gateway_record,
  node_record,
  record,
  with_app_spec,
  with_cert_spec,
  with_zone_spec,
  zone_record,
  zone_spec,
} from './cloud_schema_helpers.js'



await test('a valid multi-kind graph validates', () => {
  const graph = base_graph()
  for (const entry of graph) assert.equal(validate_record(entry).ok, true)
  assert.deepEqual(validate_graph(graph), { ok: true, records: graph })
  assert.equal(record_key(graph[0]), 'node:node1')
  assert.equal(find_record(graph, 'gateway', 'main').spec.fallback, 'hazel.example')
})

await test('a node mesh and dynamic flag are validated', () => {
  const good = node_record()
  assert.equal(validate_record(good).ok, true)
  const bad_mesh = { ...good, spec: { ...good.spec, mesh: { v4: 'not-an-ip' } } }
  const bad_dynamic = { ...good, spec: { ...good.spec, dynamic: 'yes' } }
  const extra = { ...good, spec: { ...good.spec, mesh: { v4: '100.64.0.1', v8: '::1' } } }
  assert.equal(validate_record(bad_mesh).ok, false)
  assert.equal(validate_record(bad_dynamic).ok, false)
  assert.ok(validate_record(extra).errors.some((error) => error.path === 'spec.mesh.v8'))
  const placeholder = { ...good, spec: { ...good.spec, dynamic: true } }
  assert.equal(validate_record(placeholder).ok, true)
})

await test('a node runtime block is validated', () => {
  const good = node_record()
  const runtime = { bin: '/usr/local/bin/jsrex', unit: 'jsrex.service', scope: 'system', owner: 'root', caps: 'unit', arch: 'x86_64' }
  assert.equal(validate_record({ ...good, spec: { ...good.spec, runtime } }).ok, true)
  const cases = [
    [{ ...runtime, scope: 'global' }, 'spec.runtime.scope'],
    [{ ...runtime, caps: ['net_bind_service'] }, 'spec.runtime.caps'],
    [{ ...runtime, arch: 'riscv64' }, 'spec.runtime.arch'],
    [{ ...runtime, extra: true }, 'spec.runtime.extra'],
    [{ ...runtime, bin: 'usr/local/bin/jsrex' }, 'spec.runtime.bin'],
  ]
  for (const [value, path] of cases) {
    const result = validate_record({ ...good, spec: { ...good.spec, runtime: value } })
    assert.equal(result.ok, false)
    assert.ok(result.errors.some((error) => error.path === path), `missing ${path}`)
  }
})

await test('a duplicate host across apps is rejected', () => {
  const graph = base_graph()
  const mirror = record('app', 'mirror', { hosts: { '@pr': ['union.hazel.example'] }, access: { public: true } })
  const result = validate_graph([...graph, mirror])
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message.includes('already declared')))
})

await test('a duplicate host inside one app is rejected', () => {
  const graph = base_graph()
  const spec = { ...app_spec(graph), hosts: { '@pr': ['union.hazel.example'], '@st': ['union.hazel.example'] } }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message.includes('duplicate host')))
})

await test('an unknown host scope is rejected', () => {
  const graph = base_graph()
  const spec = { ...app_spec(graph), hosts: { '@prod': ['union.hazel.example'] } }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.path === 'spec.hosts.@prod'))
})

await test('a grant tag without a namespace is rejected', () => {
  const graph = base_graph()
  const spec = { ...app_spec(graph), access: { public: false, grants: [{ tag: '@reader' }], require: { any: [], all: [] } } }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message === 'not a capability tag'))
})

await test('a reserved tag cannot be declared as a grant', () => {
  const graph = base_graph()
  const spec = { ...app_spec(graph), access: { public: false, grants: [{ tag: '@admin' }], require: { any: [], all: [] } } }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message.includes('reserved')))
})

await test('a public app may declare grants for in-app authorization', () => {
  const graph = base_graph()
  const access = { public: true, grants: [{ tag: '@union:reader', label: 'Union reader' }], require: { any: [], all: [] } }
  const spec = { ...app_spec(graph), access }
  const app = find_record(with_app_spec(graph, spec), 'app', 'union')
  assert.equal(validate_record(app).ok, true)
  assert.ok(catalog_of([app]).some((grant) => grant.tag === '@union:reader'))
})

await test('a require entry must be declared by some grant', () => {
  const graph = base_graph()
  const access = { public: false, grants: [{ tag: '@union:reader' }], require: { any: ['@union:other'], all: [] } }
  const spec = { ...app_spec(graph), access }
  const result = validate_graph([find_record(with_app_spec(graph, spec), 'app', 'union')])
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message.includes('not declared')))
})

await test('an explicit record colliding with a derived candidate needs shadow', () => {
  const graph = base_graph()
  const spec = { ...zone_spec(graph), records: [{ owner: 'union.hazel.example', type: 'A', value: '203.0.113.10', ttl: 43200 }] }
  const result = validate_graph(with_zone_spec(graph, spec))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.path === 'spec.records[0].shadow'))
})

await test('an explicit record may not carry derived fields', () => {
  const graph = base_graph()
  const entry = { owner: 'hazel.example', type: 'TXT', value: 'v=spf1 mx -all', ttl: 600, origin: 'derived' }
  const spec = { ...zone_spec(graph), records: [entry] }
  const result = validate_record(find_record(with_zone_spec(graph, spec), 'zone', 'hazel.example'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.path === 'spec.records[0].origin'))
})

await test('a proxy target must be an absolute http(s) URL', () => {
  const graph = base_graph()
  const spec = { fallback: 'hazel.example', proxies: [{ host: 'mail.hazel.example', target: '127.0.0.1:9080' }] }
  const gateway = graph.find((entry) => entry.kind === 'gateway')
  const result = validate_record({ ...gateway, spec })
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.path === 'spec.proxies[0].target'))
})

await test('a cert auto zone must exist as a managed zone', () => {
  const result = validate_graph(with_cert_spec(base_graph(), { challenge: 'dns', auto: ['lemon.example'], domains: [] }))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message === 'lemon.example is not a managed zone'))
})

await test('materialise emits only the scopes a node carries', () => {
  const graph = base_graph()
  const parked = record('app', 'parked', { hosts: { '@pr': ['parked.hazel.example'] }, enabled: false, access: { public: true } })
  const node = graph[0]
  assert.deepEqual(materialise([...graph, parked], node), [{ host: 'union.hazel.example', app: 'union', scope: '@pr' }])
})

await test('the app catalog lists active apps with a label, icon and primary host', () => {
  const branded = record('app', 'branded', {
    hosts: { '@dv': ['branded.dv.hazel.example'], '@pr': ['branded.hazel.example'] },
    label: 'Branded',
    icon: 'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"></svg>',
    tags: ['@web'],
    account: '/settings',
    access: { public: true },
  })
  const parked = record('app', 'parked', { hosts: { '@pr': ['parked.hazel.example'] }, enabled: false, access: { public: true } })
  assert.deepEqual(apps_catalog_of([app_record(), branded, parked]), [
    {
      name: 'branded',
      label: 'Branded',
      icon: 'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"></svg>',
      host: 'branded.hazel.example',
      url: 'https://branded.hazel.example',
      tags: ['@web'],
      admin: false,
      surface: 'public',
      account: '/settings',
      public: true,
      require: { any: [], all: [] },
    },
    {
      name: 'union',
      label: 'union',
      icon: '',
      host: 'union.hazel.example',
      url: 'https://union.hazel.example',
      tags: ['@book'],
      admin: false,
      surface: 'public',
      account: '',
      public: false,
      require: { any: ['@union:reader'], all: [] },
    },
  ])
})
