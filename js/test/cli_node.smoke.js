import { test, assert } from 'test:runner'
import { normalize_url, probe_init, run } from '../rt/cli/node.js'


const b64 = (value) => btoa(JSON.stringify(value)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const jwt = (payload) => `${b64({ alg: 'EdDSA' })}.${b64(payload)}.sig`
const future = Math.floor(Date.now() / 1000) + 3600

const fake = (files = {}) => {
  const { env: environment = {}, ...rest } = files
  const data = new Map(Object.entries(rest))
  const modes = new Map()
  const dirs = new Set()
  const io = {
    env: (key) => ({ HOME: '/home/test', PWD: '/work/project', ...environment })[key],
    readFile: async (path) => (data.has(path) ? data.get(path) : Promise.reject(new Error('missing'))),
    writeFile: async (path, value) => { data.set(path, value) },
    stat: async (path) => (data.has(path) ? { mode: modes.get(path) ?? 0o600 } : Promise.reject(new Error('missing'))),
    mkdir: async (path) => { dirs.add(path) },
    chmod: async (path, mode) => { modes.set(path, mode) },
    remove: async (path) => { data.delete(path) },
  }
  return { io, data, modes, dirs }
}

const memory = () => {
  const values = new Map()
  return {
    values,
    get: async (key) => values.get(key) ?? null,
    set: async (key, value) => { values.set(key, value) },
    remove: async (key) => values.delete(key),
  }
}

const base = (io, extra = {}) => ({
  io,
  secrets: memory(),
  configDir: '/cfg/jsrex',
  stateDir: '/state/jsrex',
  cwd: '/work/project',
  ...extra,
})

const nodes_file = (nodes, selected = null) => JSON.stringify({ version: 1, default: selected, nodes })
const tokens_file = (tokens) => JSON.stringify({ version: 1, tokens })

const capture = async (fn) => {
  const lines = []
  const original = console.log
  console.log = (...parts) => lines.push(parts.join(' '))
  try {
    await fn()
  } finally {
    console.log = original
  }
  return lines
}

const response = (status, body = null) => ({
  ok: status >= 200 && status < 300,
  status,
  text: async () => (body === null ? '' : JSON.stringify(body)),
  json: async () => body,
  headers: { get: () => null },
})

const fetch_of = (health, graph) => async (url) => (url.endsWith('/_health') ? health : graph)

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
