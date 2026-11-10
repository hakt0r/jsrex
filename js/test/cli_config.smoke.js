import { test, assert } from 'test:runner'
import { create_config, parse_jwt, scope_covers, sync_nodes, token_state } from '../rt/cli/config.js'


const b64 = (value) => btoa(JSON.stringify(value)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const jwt = (payload) => `${b64({ alg: 'EdDSA' })}.${b64(payload)}.sig`
const future = Math.floor(Date.now() / 1000) + 3600
const past = Math.floor(Date.now() / 1000) - 10

const fake = (files = {}) => {
  const data = new Map(Object.entries(files))
  const modes = new Map()
  const io = {
    env: (key) => ({
      HOME: '/home/test',
      XDG_CONFIG_HOME: '/cfg',
      XDG_STATE_HOME: '/state',
      PWD: '/work/project',
      ...(files.env ?? {}),
    })[key],
    readFile: async (path) => (data.has(path) ? data.get(path) : Promise.reject(new Error('missing'))),
    writeFile: async (path, value) => { data.set(path, value) },
    stat: async (path) => (data.has(path) ? { mode: modes.get(path) ?? 0o600 } : Promise.reject(new Error('missing'))),
    mkdir: async () => {},
    chmod: async (path, mode) => { modes.set(path, mode) },
    remove: async (path) => { data.delete(path) },
  }
  return { io, data, modes }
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

const null_store = { get: async () => null }

const nodes = {
  version: 1,
  default: 'node1',
  nodes: {
    node1: { url: 'https://hazel.example', ssh: 'root@hazel.example', signing_key: '/etc/jsrex/deploy-key.json', aliases: ['prod'] },
    dev: { url: 'https://dev.example', cloud_root: '/cloud' },
  },
}

await test('the global default selects a node', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes) })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const node = config.resolve_node({}, loaded, 'cloud')
  assert.equal(node.ok, true)
  assert.equal(node.name, 'node1')
  assert.equal(node.url, 'https://hazel.example')
  assert.equal(node.root, '/_cloud')
})

await test('an alias resolves to the canonical name', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes) })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const node = config.resolve_node({ node: 'prod' }, loaded)
  assert.equal(node.name, 'node1')
})

await test('a project node wins over the global default', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/work/project/.jsrex.json': JSON.stringify({ version: 1, node: 'dev' }),
  })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const node = config.resolve_node({}, loaded, 'cloud')
  assert.equal(node.name, 'dev')
  assert.equal(node.root, '/cloud')
})

await test('an explicit --node wins over the project', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/work/project/.jsrex.json': JSON.stringify({ version: 1, node: 'dev' }),
  })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  assert.equal(config.resolve_node({ node: 'node1' }, loaded).name, 'node1')
})

await test('--to wins over a node URL', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes) })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const node = config.resolve_node({ to: 'https://other.example/' }, loaded)
  assert.equal(node.url, 'https://other.example')
  assert.equal(node.name, null)
})

await test('an unknown node lists the configured names', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes) })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const node = config.resolve_node({ node: 'nope' }, loaded)
  assert.equal(node.ok, false)
  assert.deepEqual(node.nodes, ['dev', 'node1'])
})

await test('project config rejects secret keys', async () => {
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/work/project/.jsrex.json': JSON.stringify({ version: 1, node: 'node1', token: 'secret' }),
  })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  assert.equal(loaded.ok, false)
  assert.match(loaded.error, /must not contain token/)
})

await test('a node token file is read and mode-checked', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io, modes } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: { node1: { cloud: { file: '/tmp/node1.cloud', scope: ['cloud:read'], exp: future } } } }),
    '/tmp/node1.cloud': token,
  })
  modes.set('/tmp/node1.cloud', 0o600)
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, true)
  assert.equal(result.token, token)
  assert.equal(result.source, 'node:node1')
})

await test('a group-readable token file is refused', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io, modes } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: { node1: { cloud: { file: '/tmp/node1.cloud' } } } }),
    '/tmp/node1.cloud': token,
  })
  modes.set('/tmp/node1.cloud', 0o644)
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'mode')
})

await test('an expired token is reported', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: past })
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: { node1: { cloud: { value: token } } } }),
  })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'expired')
})

await test('a deploy token cannot satisfy a cloud operation', async () => {
  const token = jwt({ scope: ['auth.hazel.example'], exp: future })
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: { node1: { deploy: { value: token } } } }),
  })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'missing')
})

await test('a token in the secrets store wins over a node record', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const stale = jwt({ scope: ['cloud:read'], exp: past })
  const secrets = memory()
  secrets.values.set('node:node1:cloud', token)
  const { io } = fake({
    '/cfg/jsrex/nodes.json': JSON.stringify(nodes),
    '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: { node1: { cloud: { value: stale } } } }),
  })
  const config = create_config({ io, secrets })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, true)
  assert.equal(result.token, token)
  assert.equal(result.source, 'secret:node:node1:cloud')
})

await test('a token store error is a hard failure', async () => {
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes) })
  const config = create_config({ io, secrets: { get: async () => { throw new Error('provider missing') } } })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'secret')
  assert.match(result.message, /provider missing/)
})

await test('a fixed token env var is not consulted', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes), env: { JSREX_TOKEN: token } })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud' }, loaded, { name: 'node1' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'missing')
})

await test('explicit token flags still work with a store', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io } = fake({ '/cfg/jsrex/nodes.json': JSON.stringify(nodes), '/state/jsrex/secrets.json': '{}' })
  const config = create_config({ io, secrets: null_store })
  const loaded = await config.load()
  const result = await config.resolve_token({ operation: 'cloud', token }, loaded, { name: 'node1' })
  assert.equal(result.ok, true)
  assert.equal(result.source, 'flag')
})

await test('scope matching is exact for cloud operations', () => {
  assert.equal(scope_covers(['*'], 'cloud'), true)
  assert.equal(scope_covers(['cloud:read'], 'cloud'), true)
  assert.equal(scope_covers(['cloud:write'], 'cloud'), true)
  assert.equal(scope_covers(['cloud:read'], 'dns'), false)
  assert.equal(scope_covers(['dns:write'], 'dns'), true)
  assert.equal(scope_covers(['auth.hazel.example'], 'deploy'), true)
})

await test('JWT claims and expiry are decoded', async () => {
  const claims = await parse_jwt(jwt({ scope: ['cloud:read'], exp: future }))
  assert.deepEqual(claims.scope, ['cloud:read'])
  assert.equal(claims.exp, future)
  const state = await token_state(jwt({ scope: ['cloud:read'], exp: future }))
  assert.equal(state.expired, false)
  assert.ok(state.expiresIn > 0)
})

await test('node sync updates url and tags but not ssh', () => {
  const local = { nodes: { node1: { url: 'https://old', ssh: 'root@hazel.example', tags: ['@pr'] } } }
  const graph = [{ kind: 'node', name: 'node1', spec: { url: 'https://hazel.example', tags: ['@pr', '@web'] } }]
  const next = sync_nodes(local, graph)
  assert.equal(next.nodes.node1.url, 'https://hazel.example')
  assert.deepEqual(next.nodes.node1.tags, ['@pr', '@web'])
  assert.equal(next.nodes.node1.ssh, 'root@hazel.example')
})

await test('node sync mirrors addrs, mesh, dynamic and rdns', () => {
  const local = {
    nodes: {
      node1: { url: 'https://old', ssh: 'root@hazel.example', addrs: { v4: '1.1.1.1' }, mesh: { v4: '100.64.0.1' } },
      dev: { url: 'https://dev', dynamic: true },
    },
  }
  const graph = [
    {
      kind: 'node',
      name: 'node1',
      spec: { url: 'https://hazel.example', addrs: { v4: '203.0.113.10', v6: '2001:db8::1' }, mesh: { v4: '100.64.0.2' }, dynamic: false, rdns: 'ns1.infra.example' },
    },
    { kind: 'node', name: 'dev', spec: { url: 'https://dev' } },
  ]
  const next = sync_nodes(local, graph)
  assert.deepEqual(next.nodes.node1.addrs, { v4: '203.0.113.10', v6: '2001:db8::1' })
  assert.deepEqual(next.nodes.node1.mesh, { v4: '100.64.0.2' })
  assert.equal(next.nodes.node1.dynamic, false)
  assert.equal(next.nodes.node1.rdns, 'ns1.infra.example')
  assert.equal(next.nodes.dev.dynamic, true)
  assert.equal(next.nodes.node1.ssh, 'root@hazel.example')
})
