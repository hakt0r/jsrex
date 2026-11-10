import { test, assert } from 'test:runner'
import { check_health } from '../rt/cli/engine-health.js'
import { group_by_arch, parse_targets, plan_target, select_nodes } from '../rt/cli/engine-plan.js'

const node = (name, tags = [], runtime = {}, url = 'https://' + name + '.example') => ({
  kind: 'node',
  name,
  spec: { url, tags, runtime },
})

const local = (name, extra = {}) => ({ url: 'https://' + name + '.example', ssh: 'anx@' + name, ...extra })

const records = () => [
  node('node1', ['@pr'], { bin: '/graph/jsrex' }),
  node('echo', ['@pr', '@edge']),
  node('nibbler', ['@edge']),
  { kind: 'app', name: 'ignored' },
]

await test('parse_targets splits a comma list and trims blanks', () => {
  assert.deepEqual(parse_targets('node1, echo ,,nibbler'), ['node1', 'echo', 'nibbler'])
  assert.deepEqual(parse_targets(null), [])
  assert.deepEqual(parse_targets(['node1', '', 'echo']), ['node1', 'echo'])
})

await test('select_nodes with all keeps every node record', () => {
  const selected = select_nodes(records(), { all: 'true' })
  assert.deepEqual(selected.map((record) => record.name), ['node1', 'echo', 'nibbler'])
})

await test('select_nodes with a tag keeps matching specs only', () => {
  assert.deepEqual(select_nodes(records(), { tag: '@pr' }).map((record) => record.name), ['node1', 'echo'])
  assert.deepEqual(select_nodes(records(), { tag: '@edge' }).map((record) => record.name), ['echo', 'nibbler'])
})

await test('select_nodes with a comma target list matches names', () => {
  assert.deepEqual(select_nodes(records(), { node: 'nibbler,node1' }).map((record) => record.name), ['nibbler', 'node1'])
})

await test('select_nodes unions tag and name selections', () => {
  const selected = select_nodes(records(), { tag: '@edge', node: 'node1' })
  assert.deepEqual(selected.map((record) => record.name), ['echo', 'nibbler', 'node1'])
})

await test('select_nodes throws when nothing matches', () => {
  assert.throws(() => select_nodes(records(), { tag: '@nope' }), /no nodes matched/)
  assert.throws(() => select_nodes([], { all: true }), /no nodes matched/)
})

await test('local runtime wins over the graph runtime', () => {
  const graph = node('node1', ['@pr'], { bin: '/graph/bin', unit: 'graph.service', scope: 'system' })
  const merged = plan_target(graph, local('node1', { runtime: { bin: '/local/bin', unit: 'local.service' } }))
  assert.equal(merged.ok, true)
  assert.equal(merged.target.runtime.bin, '/local/bin')
  assert.equal(merged.target.runtime.unit, 'local.service')
  assert.equal(merged.target.runtime.scope, 'system')
})

await test('missing local runtime fields fall back to the graph runtime', () => {
  const graph = node('node1', [], { bin: '/graph/bin', arch: 'aarch64' })
  const merged = plan_target(graph, local('node1'))
  assert.equal(merged.target.runtime.bin, '/graph/bin')
  assert.equal(merged.target.arch, 'aarch64')
})

await test('a system binary fills the system defaults', () => {
  const merged = plan_target(node('node1'), local('node1', { runtime: { arch: 'x86_64' } }))
  assert.equal(merged.target.runtime.bin, '/var/www/jsrex/bin/jsrex')
  assert.equal(merged.target.runtime.scope, 'system')
  assert.equal(merged.target.runtime.owner, 'www-data:www-data')
  assert.equal(merged.target.runtime.caps, 'unit')
  assert.equal(merged.target.runtime.unit, 'jsrex.service')
})

await test('a user binary fills the user defaults', () => {
  const merged = plan_target(node('node1'), local('node1', { runtime: { bin: '/home/me/bin/jsrex', arch: 'x86_64' } }))
  assert.equal(merged.target.runtime.scope, 'user')
  assert.equal(merged.target.runtime.owner, null)
  assert.equal(merged.target.runtime.caps, 'file')
})

await test('remote_jsrex is the bin fallback before the hard default', () => {
  const merged = plan_target(node('node1'), local('node1', { remote_jsrex: '/srv/jsrex/bin/jsrex' }))
  assert.equal(merged.target.runtime.bin, '/srv/jsrex/bin/jsrex')
  assert.equal(merged.target.runtime.scope, 'user')
})

await test('the graph url is preferred and local transport always comes from the record', () => {
  const graph = node('node1', [], {}, 'https://graph.example')
  const merged = plan_target(graph, local('node1', { signing_key: '/key', deploy_root: '/_fleet' }))
  assert.equal(merged.target.url, 'https://graph.example')
  assert.equal(merged.target.ssh, 'anx@node1')
  assert.equal(merged.target.signing_key, '/key')
  assert.equal(merged.target.deploy_root, '/_fleet')
})

await test('a selected node without a local record or ssh is an error', () => {
  assert.equal(plan_target(node('node1'), null).ok, false)
  assert.match(plan_target(node('node1'), null).error, /no local record/)
  assert.equal(plan_target(node('node1'), { ssh: '' }).ok, false)
  assert.match(plan_target(node('node1'), { ssh: '' }).error, /no ssh transport/)
})

await test('group_by_arch buckets targets by arch', () => {
  const groups = group_by_arch([
    { name: 'node1', arch: 'x86_64' },
    { name: 'echo', arch: 'aarch64' },
    { name: 'nibbler', arch: 'x86_64' },
  ])
  assert.deepEqual(Object.keys(groups).sort(), ['aarch64', 'x86_64'])
  assert.deepEqual(groups.x86_64.map((target) => target.name), ['node1', 'nibbler'])
  assert.deepEqual(groups.aarch64.map((target) => target.name), ['echo'])
})

await test('check_health keeps probing a node that is still starting', async () => {
  const target = { name: 'slow', url: 'http://127.0.0.1:9' }
  const config = { resolve_token: async () => ({ ok: true, token: 't' }) }
  const on_dead_port = await check_health(target, { config, loaded: {}, healthBudgetMs: 120 })
  assert.equal(on_dead_port.status, 'failed')
  assert.ok(String(on_dead_port.error).length > 0, 'a failed probe says why')
})
