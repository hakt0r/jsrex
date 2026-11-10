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


const stamp = { at: '2026-10-22T16:00:00Z', by: 'anx' }
const record = (kind, name, spec) => ({ kind, name, revision: 1, pinned: false, updated: stamp, spec })

const node_record = () =>
  record('node', 'node1', {
    tags: ['@web', '@dns', '@pr'],
    addrs: { v4: '203.0.113.10', v6: '2001:db8::1' },
    mesh: { v4: '100.64.0.1', v6: 'fd7a:115c:a1e0::1' },
    dynamic: false,
    rdns: 'ns1.infra.example',
    url: 'https://hazel.example',
  })

const app_record = () =>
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

const zone_record = () =>
  record('zone', 'hazel.example', {
    managed: 'cloud',
    headTtl: 300,
    soa: { mname: 'ns1.infra.example', rname: 'hostmaster.hazel.example', serial: 6, refresh: 3600, retry: 600, expire: 86400, minimum: 60 },
    ns: ['ns1.infra.example', 'ns2.infra.example'],
    mail: { exchange: 'mail.hazel.example', preference: 10, ttl: 43200 },
    wildcard: '@web',
    acme: { primary: 'hazel.example', ttl: 300 },
    defaults: { record: 43200, txt: 600, ns: 43200, wildcard: 43200, acme: 300 },
    records: [{ owner: 'hazel.example', type: 'TXT', value: 'v=spf1 mx -all', ttl: 600 }],
  })

const cert_record = () => record('cert', 'cloud-wildcard', { challenge: 'dns', auto: ['hazel.example'], domains: [] })

const gateway_record = () =>
  record('gateway', 'main', {
    fallback: 'hazel.example',
    proxies: [{ host: 'mail.hazel.example', target: 'http://127.0.0.1:9080' }],
    acme: { http: 80, webroot: '/var/www/jsrex/acme' },
  })

const base_graph = () => [node_record(), app_record(), zone_record(), cert_record(), gateway_record()]

const app_spec = (records) => find_record(records, 'app', 'union').spec
const zone_spec = (records) => find_record(records, 'zone', 'hazel.example').spec

const with_app_spec = (records, spec) => records.map((entry) => (entry.kind === 'app' ? { ...entry, spec } : entry))
const with_zone_spec = (records, spec) => records.map((entry) => (entry.kind === 'zone' ? { ...entry, spec } : entry))
const with_cert_spec = (records, spec) => records.map((entry) => (entry.kind === 'cert' ? { ...entry, spec } : entry))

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

await test('an app label and icon are validated', () => {
  const graph = base_graph()
  const bad_label = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), label: '' }), 'app', 'union'))
  const bad_icon = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), icon: 'javascript:alert(1)' }), 'app', 'union'))
  const good_icon = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), icon: '/favicon.svg', label: 'Union' }), 'app', 'union'))
  assert.equal(bad_label.ok, false)
  assert.ok(bad_label.errors.some((error) => error.path === 'spec.label'))
  assert.equal(bad_icon.ok, false)
  assert.ok(bad_icon.errors.some((error) => error.path === 'spec.icon'))
  assert.equal(good_icon.ok, true)
  const good_account = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), account: '/account' }), 'app', 'union'))
  const bad_account = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), account: 'javascript:alert(1)' }), 'app', 'union'))
  assert.equal(good_account.ok, true)
  assert.equal(bad_account.ok, false)
  assert.ok(bad_account.errors.some((error) => error.path === 'spec.account'))
})

await test('a bucket validates its source, cache hosts and access', () => {
  const graph = base_graph()
  const bucket = record('bucket', 'releases', {
    host: 'union.hazel.example',
    source: 'union.dv.hazel.example',
    hosts: ['union.hazel.example', 'union.dv.hazel.example'],
    cache: { maxBytes: 1024, maxObjects: 10, ttl: 60 },
    access: { public: false, grants: [], require: { any: ['@union:reader'], all: [] } },
  })
  const valid = validate_graph([...graph, bucket])
  assert.equal(valid.ok, true, `bucket: ${JSON.stringify(valid.errors)}`)
  const tied = { ...bucket, spec: { ...bucket.spec, source: 'union.hazel.example' } }
  const same = validate_record(tied)
  assert.equal(same.ok, false)
  assert.ok(same.errors.some((error) => error.path === 'spec.source'))
  const bad_name = { ...bucket, name: 'Releases' }
  assert.equal(validate_record(bad_name).ok, false)
  const missing = { ...bucket, spec: { ...bucket.spec, hosts: undefined, source: undefined } }
  assert.equal(validate_graph([...graph, { ...missing, spec: { ...missing.spec, host: 'nope.hazel.example' } }]).ok, false)
})

await test('a bucket root must be an absolute path without parent segments', () => {
  const bucket = (root) => record('bucket', 'movies', { host: 'storage.hazel.example', root })
  assert.equal(validate_record(bucket('/storage/Movies')).ok, true)
  for (const root of ['', 'Movies', '/storage/../etc', '../Movies', '/storage/Movies/..', 2024]) {
    assert.equal(validate_record(bucket(root)).ok, false, `root ${JSON.stringify(root)} must be rejected`)
  }
})

await test('the catalog includes inactive grants', () => {
  const parked = record('app', 'parked', {
    enabled: false,
    access: { public: false, grants: [{ tag: '@parked:reader', label: 'Parked reader' }], require: { any: [], all: [] } },
  })
  const catalog = catalog_of([app_record(), parked])
  assert.deepEqual(catalog, [
    { tag: '@parked:reader', label: 'Parked reader', description: '', app: 'parked', active: false },
    { tag: '@union:reader', label: 'Union reader', description: 'Read Union for our Kids', app: 'union', active: true },
  ])
})

await test('the tag and fqdn predicates reject malformed values', () => {
  assert.equal(is_fqdn('union.hazel.example'), true)
  assert.equal(is_fqdn('Union.hazel.example'), false)
  assert.equal(is_fqdn('union.hazel.example.'), false)
  assert.equal(is_wildcard('*.hazel.example'), true)
  assert.equal(is_wildcard('hazel.example'), false)
  assert.equal(is_tag('@union'), true)
  assert.equal(is_tag('union'), false)
  assert.equal(is_capability('@union:reader'), true)
  assert.equal(is_capability('@pr'), false)
})

await test('app zone and dns values are validated', () => {
  const graph = base_graph()
  const bad_zone = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), zone: 'Bad_Host' }), 'app', 'union'))
  const bad_dns = validate_record(find_record(with_app_spec(graph, { ...app_spec(graph), dns: 'cname' }), 'app', 'union'))
  assert.equal(bad_zone.ok, false)
  assert.ok(bad_zone.errors.some((error) => error.path === 'spec.zone'))
  assert.equal(bad_dns.ok, false)
  assert.ok(bad_dns.errors.some((error) => error.path === 'spec.dns'))
})

await test('a dns cert domain is valid while its zone is legacy', () => {
  const legacy = base_graph().map((entry) =>
    entry.kind === 'zone' ? { ...entry, spec: { ...entry.spec, managed: 'legacy' } } : entry
  )
  const result = validate_graph(with_cert_spec(legacy, { challenge: 'dns', domains: ['hazel.example', '*.hazel.example'] }))
  assert.equal(result.ok, true)
})

await test('a named cert reference must exist in the graph', () => {
  const graph = base_graph()
  const missing = validate_graph(with_app_spec(graph, { ...app_spec(graph), cert: 'nope' }))
  const present = validate_graph(with_app_spec(graph, { ...app_spec(graph), cert: 'cloud-wildcard' }))
  assert.equal(missing.ok, false)
  assert.ok(missing.errors.some((error) => error.message === 'nope is not a cert record'))
  assert.equal(present.ok, true)
})

await test('a dns alias app needs a primary host', () => {
  const graph = base_graph()
  const spec = { ...app_spec(graph), dns: 'alias', hosts: {} }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.path === 'spec.hosts'))
})

await test('duplicate grant tags inside one app are rejected', () => {
  const graph = base_graph()
  const grants = [{ tag: '@union:reader' }, { tag: '@union:reader' }]
  const spec = { ...app_spec(graph), access: { public: false, grants, require: { any: [], all: [] } } }
  const result = validate_record(find_record(with_app_spec(graph, spec), 'app', 'union'))
  assert.equal(result.ok, false)
  assert.ok(result.errors.some((error) => error.message === 'duplicate grant @union:reader'))
})

await test('soa serial accepts the literal "auto"', () => {
  const graph = base_graph()
  const zone = zone_spec(graph)
  const spec = { ...zone, soa: { ...zone.soa, serial: 'auto' } }
  const result = validate_record(find_record(with_zone_spec(graph, spec), 'zone', 'hazel.example'))
  assert.equal(result.ok, true)
})

await test('zone nested values are validated', () => {
  const graph = base_graph()
  const zone = zone_spec(graph)
  const cases = [
    [{ ...zone, soa: { ...zone.soa, serial: -1 } }, 'spec.soa.serial'],
    [{ ...zone, soa: { ...zone.soa, bogus: 1 } }, 'spec.soa.bogus'],
    [{ ...zone, ns: ['ns1.infra.example', 'NOT A HOST'] }, 'spec.ns[1]'],
    [{ ...zone, mail: { ...zone.mail, preference: -1 } }, 'spec.mail.preference'],
    [{ ...zone, acme: { ...zone.acme, extra: 1 } }, 'spec.acme.extra'],
    [{ ...zone, defaults: { ...zone.defaults, bogus: 1 } }, 'spec.defaults.bogus'],
  ]
  for (const [spec, path] of cases) {
    const result = validate_record(find_record(with_zone_spec(graph, spec), 'zone', 'hazel.example'))
    assert.equal(result.ok, false)
    assert.ok(result.errors.some((error) => error.path === path), `missing ${path}`)
  }
})

await test('gateway acme values and wildcard proxy hosts are validated', () => {
  const graph = base_graph()
  const gateway = find_record(graph, 'gateway', 'main')
  const wildcard = validate_record({ ...gateway, spec: { ...gateway.spec, proxies: [{ host: '*.hazel.example', target: 'http://127.0.0.1:9080' }] } })
  const bad_port = validate_record({ ...gateway, spec: { ...gateway.spec, acme: { http: 70000, webroot: '/srv/acme' } } })
  const bad_root = validate_record({ ...gateway, spec: { ...gateway.spec, acme: { http: 80, webroot: 'srv/acme' } } })
  const extra = validate_record({ ...gateway, spec: { ...gateway.spec, acme: { http: 80, webroot: '/srv/acme', extra: 1 } } })
  assert.equal(wildcard.ok, true)
  assert.equal(bad_port.ok, false)
  assert.equal(bad_root.ok, false)
  assert.equal(extra.ok, false)
  assert.ok(extra.errors.some((error) => error.path === 'spec.acme.extra'))
})

await test('a @dv host does not require a shadow record on a @pr node', () => {
  const graph = base_graph()
  const spec = { ...zone_spec(graph), records: [{ owner: 'union.dv.hazel.example', type: 'A', value: '203.0.113.10', ttl: 43200 }] }
  assert.equal(validate_graph(with_zone_spec(graph, spec)).ok, true)
})
