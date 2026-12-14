// Smoke tests for cloud schema app catalog, bucket and predicate validation.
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
  validate_graph,
  validate_record,
} from '../rt/cloud/schema.js'
import {
  app_record,
  app_spec,
  base_graph,
  with_app_spec,
  with_cert_spec,
  with_zone_spec,
  cert_record,
  node_record,
  record,
  zone_record,
  zone_spec,
} from './cloud_schema_helpers.js'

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
