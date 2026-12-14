import { test, assert } from 'test:runner'
import { normalize_url, probe_init, run } from '../rt/cli/node.js'

import { base, capture, fake, fetch_of, future, jwt, memory, nodes_file, response, tokens_file } from './cli_node_helpers.js'


await test('urls must be https without a trailing slash', () => {
  assert.equal(normalize_url('https://hazel.example/'), 'https://hazel.example')
  assert.equal(normalize_url('http://hazel.example'), null)
  assert.equal(normalize_url('https://'), null)
})

await test('probe init dials the mesh address and keeps the URL host for SNI', () => {
  assert.deepEqual(probe_init({ url: 'https://node4.hazel.example', mesh: { v4: '100.64.0.3' } }), { address: '100.64.0.3:443', serverName: 'node4.hazel.example' })
  assert.deepEqual(probe_init({ url: 'https://node3.hazel.example', mesh: { v6: 'fd7a:115c:a1e0::10' } }), { address: '[fd7a:115c:a1e0::10]:443', serverName: 'node3.hazel.example' })
  assert.deepEqual(probe_init({ url: 'https://node1.hazel.example' }), {})
})

await test('add writes nodes.json with mode 0644', async () => {
  const { io, data, modes } = fake()
  await run(base(io, { verb: 'add', name: 'node1', url: 'https://hazel.example/', ssh: 'root@hazel.example', signingKey: '/etc/key.json', aliases: ['prod'] }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json'))
  assert.equal(saved.nodes.node1.url, 'https://hazel.example')
  assert.equal(saved.nodes.node1.ssh, 'root@hazel.example')
  assert.equal(saved.nodes.node1.signing_key, '/etc/key.json')
  assert.deepEqual(saved.nodes.node1.aliases, ['prod'])
  assert.equal(modes.get('/cfg/jsrex/nodes.json'), 0o644)
})

await test('add stores addrs, mesh, dynamic and rdns', async () => {
  const { io, data } = fake()
  await run(base(io, {
    verb: 'add',
    name: 'node1',
    url: 'https://hazel.example',
    v4: '203.0.113.10',
    v6: '2001:db8::1',
    meshV4: '100.64.0.1',
    meshV6: 'fd7a:115c:a1e0::1',
    dynamic: true,
    rdns: 'ns1.infra.example',
  }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json')).nodes.node1
  assert.deepEqual(saved.addrs, { v4: '203.0.113.10', v6: '2001:db8::1' })
  assert.deepEqual(saved.mesh, { v4: '100.64.0.1', v6: 'fd7a:115c:a1e0::1' })
  assert.equal(saved.dynamic, true)
  assert.equal(saved.rdns, 'ns1.infra.example')
})

await test('add omits empty address objects and a false dynamic flag', async () => {
  const { io, data } = fake()
  await run(base(io, { verb: 'add', name: 'node1', url: 'https://hazel.example' }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json')).nodes.node1
  assert.equal('addrs' in saved, false)
  assert.equal('mesh' in saved, false)
  assert.equal('dynamic' in saved, false)
})

await test('add refuses a duplicate without --force', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }) })
  await assert.rejects(run(base(io, { verb: 'add', name: 'node1', url: 'https://other.example' })), /already exists/)
})

await test('add replaces an existing node with --force', async () => {
  const { io, data } = fake({ '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://old.example', tags: ['@pr'] } }) })
  await run(base(io, { verb: 'add', name: 'node1', url: 'https://hazel.example', force: true }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json'))
  assert.equal(saved.nodes.node1.url, 'https://hazel.example')
  assert.deepEqual(saved.nodes.node1.tags, ['@pr'])
})

await test('add --force keeps a runtime block', async () => {
  const runtime = { unit: 'jsrex-sz.service', scope: 'system', caps: 'unit', arch: 'x86_64' }
  const { io, data } = fake({ '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://old.example', runtime } }) })
  await run(base(io, { verb: 'add', name: 'node1', url: 'https://hazel.example', force: true }))
  assert.deepEqual(JSON.parse(data.get('/cfg/jsrex/nodes.json')).nodes.node1.runtime, runtime)
})

await test('--default selects the global default', async () => {
  const { io, data } = fake()
  await run(base(io, { verb: 'add', name: 'node1', url: 'https://hazel.example', default: true }))
  assert.equal(JSON.parse(data.get('/cfg/jsrex/nodes.json')).default, 'node1')
})

await test('list shows nodes and token kinds', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', aliases: ['prod'], ssh: 'root@hazel.example' } }, 'node1'),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: 'secret', exp: future } } }),
  })
  const lines = await capture(() => run(base(io, { verb: 'list' })))
  const text = lines.join('\n')
  assert.match(text, /node1/)
  assert.match(text, /https:\/\/hazel\.example/)
  assert.match(text, /prod/)
  assert.match(text, /cloud=/)
  assert.doesNotMatch(text, /secret/)
})

await test('show resolves an alias through to the canonical node', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', aliases: ['prod'] } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: 'secret', exp: future } } }),
  })
  const lines = await capture(() => run(base(io, { verb: 'show', name: 'prod' })))
  assert.match(lines.join('\n'), /node1/)
  assert.doesNotMatch(lines.join('\n'), /secret/)
})

await test('use changes the global default', async () => {
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' }, dev: { url: 'https://dev.example' } }, 'node1'),
  })
  await run(base(io, { verb: 'use', name: 'dev' }))
  assert.equal(JSON.parse(data.get('/cfg/jsrex/nodes.json')).default, 'dev')
})

await test('use --local writes a project file with no secrets', async () => {
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', ssh: 'root@hazel.example' } }),
  })
  await run(base(io, { verb: 'use', name: 'node1', local: true }))
  const written = JSON.parse(data.get('/work/project/.jsrex.json'))
  assert.deepEqual(written, { version: 1, node: 'node1' })
  assert.equal('ssh' in written, false)
  assert.equal('token' in written, false)
})

await test('rename rewrites the node key and token group', async () => {
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example', ssh: 'root@hazel.example' } }, 'node1'),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { file: '/state/jsrex/tokens/node1.cloud.token', exp: future } } }),
  })
  await run(base(io, { verb: 'rename', name: 'node1', operands: ['prod'] }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json'))
  assert.ok(saved.nodes.prod)
  assert.equal(saved.nodes.node1, undefined)
  assert.equal(saved.default, 'prod')
  const tokens = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.ok(tokens.tokens.prod)
  assert.equal(tokens.tokens.node1, undefined)
  assert.equal(tokens.tokens.prod.cloud.file, '/state/jsrex/tokens/node1.cloud.token')
})

await test('rm refuses a node with tokens without --force or --purge', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: jwt({ exp: future }) } } }),
  })
  await assert.rejects(run(base(io, { verb: 'rm', name: 'node1' })), /--force or --purge/)
})

await test('rm --force removes metadata but leaves token files', async () => {
  const file = '/state/jsrex/tokens/node1.cloud.token'
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }, 'node1'),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { file, exp: future } } }),
    [file]: 'secret',
  })
  await run(base(io, { verb: 'rm', name: 'node1', force: true }))
  const saved = JSON.parse(data.get('/cfg/jsrex/nodes.json'))
  assert.equal(saved.nodes.node1, undefined)
  assert.equal(saved.default, null)
  assert.equal(JSON.parse(data.get('/state/jsrex/tokens.json')).tokens.node1, undefined)
  assert.ok(data.has(file))
})

await test('rm --purge deletes token files', async () => {
  const file = '/state/jsrex/tokens/node1.cloud.token'
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { file, exp: future } } }),
    [file]: 'secret',
  })
  await run(base(io, { verb: 'rm', name: 'node1', purge: true }))
  assert.equal(data.has(file), false)
  assert.equal(JSON.parse(data.get('/state/jsrex/tokens.json')).tokens.node1, undefined)
})

await test('rm --purge removes a secret-backed token', async () => {
  const secret = 'node:node1:cloud'
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { secret, exp: future } } }),
  })
  const secrets = memory()
  secrets.values.set(secret, 'jwt')
  await run(base(io, { verb: 'rm', name: 'node1', purge: true, secrets }))
  assert.equal(secrets.values.has(secret), false)
  assert.equal(JSON.parse(data.get('/state/jsrex/tokens.json')).tokens.node1, undefined)
})

await test('rename moves a secret-backed token to the new name', async () => {
  const { io, data } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { secret: 'node:node1:cloud', exp: future } } }),
  })
  const secrets = memory()
  secrets.values.set('node:node1:cloud', 'jwt')
  await run(base(io, { verb: 'rename', name: 'node1', operands: ['prod'], secrets }))
  assert.equal(secrets.values.get('node:prod:cloud'), 'jwt')
  assert.equal(secrets.values.has('node:node1:cloud'), false)
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.equal(meta.tokens.prod.cloud.secret, 'node:prod:cloud')
})

await test('list --json omits token values', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({ node1: { cloud: { value: 'super-secret', exp: future } } }),
  })
  const lines = await capture(() => run(base(io, { verb: 'list', json: true })))
  const text = lines.join('\n')
  assert.doesNotMatch(text, /super-secret/)
  const body = JSON.parse(text)
  assert.equal(body.nodes[0].hasCloud, true)
  assert.equal(body.nodes[0].hasDeploy, false)
  assert.ok(body.nodes[0].expiresIn > 0)
})

await test('show --json exposes tags, remote, roots and the runtime block', async () => {
  const runtime = {
    bin: '/usr/local/bin/jsrex',
    unit: 'jsrex.service',
    scope: 'system',
    owner: 'root',
    caps: ['net_bind_service'],
    arch: 'x86_64',
  }
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({
      node1: {
        url: 'https://hazel.example',
        tags: ['@web', '@prod'],
        remote_jsrex: '/usr/local/bin/jsrex',
        deploy_root: '/srv/deploy',
        cloud_root: '/_cloud',
        runtime,
      },
    }),
    '/state/jsrex/tokens.json': tokens_file({}),
  })
  const lines = await capture(() => run(base(io, { verb: 'show', name: 'node1', json: true })))
  const body = JSON.parse(lines.join('\n'))
  assert.deepEqual(body.tags, ['@web', '@prod'])
  assert.equal(body.remoteJsrex, '/usr/local/bin/jsrex')
  assert.equal(body.deployRoot, '/srv/deploy')
  assert.equal(body.cloudRoot, '/_cloud')
  assert.deepEqual(body.runtime, runtime)
})

await test('list --json defaults tags to [] and remote, roots, runtime to null', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': nodes_file({ node1: { url: 'https://hazel.example' } }),
    '/state/jsrex/tokens.json': tokens_file({}),
  })
  const lines = await capture(() => run(base(io, { verb: 'list', json: true })))
  const body = JSON.parse(lines.join('\n'))
  assert.deepEqual(body.nodes[0].tags, [])
  assert.equal(body.nodes[0].remoteJsrex, null)
  assert.equal(body.nodes[0].deployRoot, null)
  assert.equal(body.nodes[0].cloudRoot, null)
  assert.equal(body.nodes[0].runtime, null)
})
