// Smoke tests for node sync, apply and health commands.
import { test, assert } from 'test:runner'
import { run } from '../rt/cli/node.js'
import {
  base,
  capture,
  fake,
  fetch_of,
  future,
  jwt,
  nodes_file,
  response,
  tokens_file,
} from './cli_node_helpers.js'

await test('sync --dry-run reports the diff without writing', async () => {
  const original = nodes_file({ node1: { url: 'https://old.example', ssh: 'root@hazel.example', aliases: ['prod'], tags: ['@pr'] } })
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': original,
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt({ scope: ['cloud:read'], exp: future }) } } }),
  })
  const graph = { records: [{ kind: 'node', name: 'node1', spec: { url: 'https://hazel.example', tags: ['@pr', '@web'] } }] }
  const lines = await capture(() => run(base(io, { verb: 'sync', name: 'node1', dryRun: true, fetch: fetch_of(response(200), response(200, graph)) })))
  assert.equal(data.get('/cfg/jsrex/nodes.json'), original)
  assert.match(lines.join('\n'), /dry run/)
})

await test('sync updates url and tags but leaves ssh, key, aliases and tokens', async () => {
  const tokens = tokens_file({ node1: { cloud: { value: jwt({ scope: ['cloud:read'], exp: future }) } } })
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://old.example', ssh: 'root@hazel.example', signing_key: '/etc/key.json', aliases: ['prod'], tags: ['@pr'] } }),
    '/state/jsrex/tokens.json': tokens,
  })
  const graph = { records: [{ kind: 'node', name: 'node1', spec: { url: 'https://hazel.example', tags: ['@pr', '@web'], addrs: { v4: '203.0.113.10' }, mesh: { v4: '100.64.0.1' }, dynamic: true, rdns: 'ns1.infra.example', runtime: { unit: 'jsrex-node1.service', arch: 'aarch64' } } }] }
  await run(base(io, { verb: 'sync', name: 'node1', fetch: fetch_of(response(200), response(200, graph)) }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json')).nodes.node1
  assert.equal(saved.url, 'https://hazel.example')
  assert.deepEqual(saved.tags, ['@pr', '@web'])
  assert.deepEqual(saved.addrs, { v4: '203.0.113.10' })
  assert.deepEqual(saved.mesh, { v4: '100.64.0.1' })
  assert.equal(saved.dynamic, true)
  assert.equal(saved.rdns, 'ns1.infra.example')
  assert.deepEqual(saved.runtime, { unit: 'jsrex-node1.service', arch: 'aarch64' })
  assert.equal(saved.ssh, 'root@hazel.example')
  assert.equal(saved.signing_key, '/etc/key.json')
  assert.deepEqual(saved.aliases, ['prod'])
  assert.equal(data.get('/state/jsrex/tokens.json'), tokens)
})

await test('sync keeps a local runtime when the graph omits it', async () => {
  const runtime = { unit: 'jsrex-node1.service', scope: 'user' }
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://old.example', runtime } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt({ scope: ['cloud:read'], exp: future }) } } }),
  })
  const graph = { records: [{ kind: 'node', name: 'node1', spec: { url: 'https://hazel.example' } }] }
  await run(base(io, { verb: 'sync', name: 'node1', fetch: fetch_of(response(200), response(200, graph)) }))
  assert.deepEqual(JSON.parse(data.get('/cfg/jsrex/nodes.json')).nodes.node1.runtime, runtime)
})

await test('apply --dry-run reports records without sending', async () => {
  const runtime = { bin: '/usr/local/bin/jsrex', scope: 'system', arch: 'x86_64' }
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', addrs: { v4: '203.0.113.10' }, mesh: { v4: '100.64.0.1' }, dynamic: true, rdns: 'ns1.infra.example', runtime } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt({ scope: ['cloud:read', 'cloud:write'], exp: future }) } } }),
  })
  const calls = []
  const fetch = async (url, init) => {
    calls.push({ url, init })
    return response(200)
  }
  const lines = await capture(() => run(base(io, { verb: 'apply', name: 'node1', dryRun: true, json: true, fetch })))
  const body = JSON.parse(lines.join('\n'))
  assert.equal(calls.length, 0)
  assert.equal(body.dryRun, true)
  assert.deepEqual(body.records, [
    {
      name: 'node1',
      spec: {
        url: 'https://hazel.example',
        addrs: { v4: '203.0.113.10' },
        mesh: { v4: '100.64.0.1' },
        rdns: 'ns1.infra.example',
        dynamic: true,
        runtime,
      },
    },
  ])
})

await test('apply PUTs each node record to its cloud root', async () => {
  const jwt_value = jwt({ scope: ['cloud:read', 'cloud:write'], exp: future })
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', cloud_root: '/_cloud', tags: ['@pr'] } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt_value, exp: future } } }),
  })
  const calls = []
  const fetch = async (url, init) => {
    calls.push({ url, init })
    return response(200)
  }
  const lines = await capture(() => run(base(io, { verb: 'apply', name: 'node1', fetch })))
  assert.equal(calls.length, 1)
  assert.equal(calls[0].url, 'https://hazel.example/_cloud/record/node/node1')
  assert.equal(calls[0].init.method, 'PUT')
  assert.equal(calls[0].init.headers.authorization, 'Bearer ' + jwt_value)
  assert.equal(calls[0].init.headers['content-type'], 'application/json')
  assert.deepEqual(JSON.parse(calls[0].init.body), { url: 'https://hazel.example', tags: ['@pr'] })
  assert.match(lines.join('\n'), /applied node1/)
})

await test('node test reports health and cloud auth without the token', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: token, exp: future } } }),
  })
  const lines = await capture(() => run(base(io, { verb: 'test', name: 'node1', json: true, fetch: fetch_of(response(200), response(200, { records: [] })) })))
  const text = lines.join('\n')
  assert.doesNotMatch(text, new RegExp(token))
  const body = JSON.parse(text)
  assert.equal(body.health.ok, true)
  assert.equal(body.auth.status, 200)
  assert.equal(body.auth.source, 'node:node1')
})

await test('node test fails on a rejected token', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt({ scope: ['cloud:read'], exp: future }), exp: future } } }),
  })
  const options = base(io, { verb: 'test', name: 'node1', fetch: fetch_of(response(200), response(401)) })
  await assert.rejects(capture(() => run(options)), /test failed/)
})

await test('an unknown node exits with a one-line error', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }) })
  await assert.rejects(run(base(io, { verb: 'show', name: 'nope' })), /unknown node/)
})
