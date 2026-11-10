import { test, assert } from 'test:runner'
import { run } from '../rt/cli/token.js'
import * as TOKENS from '../rt/cli/tokens.js'


const b64 = (value) => btoa(JSON.stringify(value)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const jwt = (payload) => `${b64({ alg: 'EdDSA' })}.${b64(payload)}.sig`
const now = Date.now()
const future = Math.floor(now / 1000) + 3600
const past = Math.floor(now / 1000) - 10
const CLOUD_SCOPE = ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write']

const NODES = {
  version: 1,
  default: 'node1',
  nodes: {
    node1: {
      url: 'https://hazel.example',
      ssh: 'root@hazel.example',
      remote_jsrex: '/var/www/jsrex/bin/jsrex',
      signing_key: '/etc/jsrex/deploy-key.json',
      aliases: ['prod'],
    },
    dev: { url: 'https://dev.example' },
  },
}

const fake = (files = {}) => {
  const data = new Map(Object.entries(files))
  const modes = new Map()
  const io = {
    env: (key) => ({
      HOME: '/home/test',
      XDG_CONFIG_HOME: '/cfg',
      XDG_STATE_HOME: '/state',
      PWD: '/work/project',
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

const nodes_file = () => ({ '/cfg/jsrex/nodes.json': JSON.stringify(NODES) })
const runner_for = (token, seen = null) => async (spec) => {
  if (seen) seen.push(spec)
  return { code: 0, success: true, stdout: `${token}\n`, stderr: '' }
}

const captured = () => {
  const lines = []
  return { lines, print: (line) => lines.push(line) }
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

const exec = (options, deps = {}) => run(options, { secrets: memory(), ...deps })

await test('preset scopes resolve', () => {
  assert.deepEqual(TOKENS.preset_scope('deploy'), ['*'])
  assert.deepEqual(TOKENS.preset_scope('deploy', ['a.example']), ['a.example'])
  assert.deepEqual(TOKENS.preset_scope('cloud'), ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write'])
  assert.deepEqual(TOKENS.preset_scope('ops'), ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write'])
  assert.deepEqual(TOKENS.preset_scope('read'), ['cloud:read'])
  assert.deepEqual(TOKENS.preset_scope('dns'), ['dns:write'])
  assert.deepEqual(TOKENS.preset_scope('certs'), ['certs:write'])
  assert.deepEqual(TOKENS.preset_scope('gate'), ['gate:write'])
  assert.deepEqual(TOKENS.preset_scope('gateway'), ['gateway:write'])
  assert.equal(TOKENS.preset_scope('nope'), null)
})

await test('custom scopes parse and select kind deploy', () => {
  assert.deepEqual(TOKENS.resolve_scope({ scope: 'cloud:read, dns:write' }), {
    ok: true,
    kind: 'deploy',
    scope: ['cloud:read', 'dns:write'],
  })
  assert.deepEqual(TOKENS.resolve_scope({ preset: 'deploy', hosts: 'a.example,b.example' }), {
    ok: true,
    kind: 'deploy',
    scope: ['a.example', 'b.example'],
  })
  assert.equal(TOKENS.resolve_scope({}).ok, false)
  assert.equal(TOKENS.resolve_scope({ preset: 'nope' }).ok, false)
  assert.equal(TOKENS.resolve_scope({ preset: 'cloud', scope: 'cloud:read' }).ok, false)
  assert.equal(TOKENS.resolve_scope({ scope: 'cloud:read;rm' }).ok, false)
})

await test('ssh argv is one shell string and unsafe values are rejected', () => {
  const plan = TOKENS.ssh_argv({
    ssh: 'root@hazel.example',
    remote_jsrex: '/var/www/jsrex/bin/jsrex',
    signing_key: '/etc/jsrex/deploy-key.json',
    scope: ['cloud:read', 'cloud:write'],
    ttl: 900,
  })
  assert.deepEqual(plan.args, [
    '-o', 'BatchMode=yes', 'root@hazel.example',
    "/var/www/jsrex/bin/jsrex deploy token --key '/etc/jsrex/deploy-key.json' --scope 'cloud:read,cloud:write' --ttl 900",
  ])
  assert.ok(TOKENS.ssh_argv({ ssh: 'root@hazel.example; rm -rf /', scope: ['*'] }) instanceof Error)
  assert.ok(TOKENS.ssh_argv({ ssh: 'root@hazel.example', remote_jsrex: "/bin/it's", scope: ['*'] }) instanceof Error)
  assert.ok(TOKENS.ssh_argv({ ssh: 'root@hazel.example', signing_key: '/etc/key\n', scope: ['*'] }) instanceof Error)
  assert.ok(TOKENS.ssh_argv({ ssh: 'root@hazel.example', scope: ['bad;scope'] }) instanceof Error)
  assert.ok(TOKENS.ssh_argv({ ssh: 'root@hazel.example', ttl: 0, scope: ['*'] }) instanceof Error)
})

await test('mint runs ssh, verifies the jwt, stores it in secrets, records metadata', async () => {
  const token = jwt({ scope: CLOUD_SCOPE, exp: future })
  const { io, data, modes } = fake(nodes_file())
  const secrets = memory()
  const seen = []
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'cloud', ttl: 900, json: false },
    { io, secrets, run: runner_for(token, seen), now, print: out.print },
  )
  assert.equal(result.ok, true)
  assert.equal(seen.length, 1)
  assert.equal(seen[0].program, 'ssh')
  assert.equal(secrets.values.get('node:node1:cloud'), token)
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.equal(meta.tokens.node1.cloud.secret, 'node:node1:cloud')
  assert.equal(meta.tokens.node1.cloud.file, undefined)
  assert.deepEqual(meta.tokens.node1.cloud.scope, CLOUD_SCOPE)
  assert.equal(meta.tokens.node1.cloud.exp, future)
  assert.equal(meta.tokens.node1.cloud.via, 'ssh')
  assert.match(meta.tokens.node1.cloud.minted, /Z$/)
  assert.equal(modes.get('/state/jsrex/tokens.json'), 0o600)
  assert.ok(out.lines.every((line) => !line.includes(token)))
})

await test('mint honors --kind for an existing token slot', async () => {
  const scope = TOKENS.preset_scope('ops')
  const token = jwt({ scope, exp: future })
  const { io, data } = fake(nodes_file())
  const secrets = memory()
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'ops', kind: 'cloud' },
    { io, secrets, run: runner_for(token), now, print: out.print },
  )
  assert.equal(result.ok, true)
  assert.equal(result.kind, 'cloud')
  assert.equal(secrets.values.get('node:node1:cloud'), token)
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.deepEqual(meta.tokens.node1.cloud.scope, scope)
})

await test('an alias resolves to the canonical node', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'prod', preset: 'read' },
    { io, run: runner_for(token), now, print: out.print },
  )
  assert.equal(result.ok, true)
  assert.equal(result.node, 'node1')
  assert.equal(result.kind, 'read')
})

await test('mint rejects an expired token', async () => {
  const token = jwt({ scope: ['cloud:read', 'cloud:write'], exp: past })
  const { io, data } = fake(nodes_file())
  const secrets = memory()
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'cloud' },
    { io, secrets, run: runner_for(token), now, print: out.print },
  )
  assert.equal(result.ok, false)
  assert.match(result.error, /expired/)
  assert.equal(secrets.values.size, 0)
  assert.equal(data.has('/state/jsrex/tokens/node1.cloud.token'), false)
})

await test('mint rejects a scope the token does not cover', async () => {
  const token = jwt({ scope: ['dns:write'], exp: future })
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'cloud' },
    { io, run: runner_for(token), now, print: out.print },
  )
  assert.equal(result.ok, false)
  assert.match(result.error, /does not cover/)
})

await test('mint rejects a malformed token', async () => {
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'cloud' },
    { io, run: runner_for('not-a-jwt'), now, print: out.print },
  )
  assert.equal(result.ok, false)
  assert.match(result.error, /invalid token/)
})

await test('mint needs ssh on the node', async () => {
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'dev', preset: 'read' },
    { io, run: runner_for(jwt({ scope: ['cloud:read'], exp: future })), now, print: out.print },
  )
  assert.equal(result.ok, false)
  assert.match(result.error, /ssh/)
})

await test('mint without preset or scope fails', async () => {
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec({ verb: 'mint', node: 'node1' }, { io, now, print: out.print })
  assert.equal(result.ok, false)
  assert.match(result.error, /preset or --scope/)
})

await test('list never prints a token value and reports the source', async () => {
  const secret = jwt({ scope: ['*'], exp: future })
  const tokens = {
    version: 1,
    tokens: {
      node1: { cloud: { file: '/state/jsrex/tokens/node1.cloud.token', scope: ['cloud:read'], exp: future, via: 'ssh' } },
      dev: { deploy: { value: secret, scope: ['*'], exp: future } },
    },
  }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const result = await exec({ verb: 'list', json: true }, { io, now, print: out.print })
  assert.equal(result.ok, true)
  const rows = JSON.parse(out.lines[0])
  assert.equal(rows.length, 2)
  assert.ok(out.lines.every((line) => !line.includes(secret)))
  assert.ok(rows.every((row) => row.value === undefined))
  const dev = rows.find((row) => row.node === 'dev')
  assert.equal(dev.source, 'inline')
  const node1 = rows.find((row) => row.node === 'node1')
  assert.equal(node1.source, 'ssh')
  assert.equal(node1.file, '/state/jsrex/tokens/node1.cloud.token')
})

await test('list filters by node', async () => {
  const tokens = {
    version: 1,
    tokens: {
      node1: { cloud: { file: '/a', scope: ['cloud:read'], exp: future, via: 'ssh' } },
      dev: { deploy: { file: '/b', scope: ['*'], exp: future, via: 'ssh' } },
    },
  }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const result = await exec({ verb: 'list', node: 'prod', json: true }, { io, now, print: out.print })
  assert.equal(result.ok, true)
  const rows = JSON.parse(out.lines[0])
  assert.equal(rows.length, 1)
  assert.equal(rows[0].node, 'node1')
})

await test('mint without --ttl defaults to a 24-hour token', async () => {
  const token = jwt({ scope: ['cloud:read'], exp: future })
  const { io } = fake(nodes_file())
  const seen = []
  const out = captured()
  const result = await exec(
    { verb: 'mint', node: 'node1', preset: 'read' },
    { io, run: runner_for(token, seen), now, print: out.print },
  )
  assert.equal(result.ok, true)
  assert.deepEqual(seen[0].args.slice(-1), [
    `/var/www/jsrex/bin/jsrex deploy token --key '/etc/jsrex/deploy-key.json' --scope 'cloud:read' --ttl 86400`,
  ])
})

await test('refresh re-mints with the stored scope and updates the record', async () => {
  const token = jwt({ scope: CLOUD_SCOPE, exp: future })
  const { io, data } = fake(nodes_file())
  const out = captured()
  const secrets = memory()
  const first = await exec(
    { verb: 'mint', node: 'node1', preset: 'cloud' },
    { io, secrets, run: runner_for(token), now, print: out.print },
  )
  assert.equal(first.ok, true)
  const refreshed = jwt({ scope: CLOUD_SCOPE, exp: future + 100 })
  const seen = []
  const second = await exec(
    { verb: 'refresh', node: 'node1', kind: 'cloud' },
    { io, secrets, run: runner_for(refreshed, seen), now, print: out.print },
  )
  assert.equal(second.ok, true)
  assert.deepEqual(seen[0].args.slice(-1), [
    `/var/www/jsrex/bin/jsrex deploy token --key '/etc/jsrex/deploy-key.json' --scope '${CLOUD_SCOPE.join(',')}' --ttl 86400`,
  ])
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.equal(meta.tokens.node1.cloud.exp, future + 100)
  assert.equal(secrets.values.get('node:node1:cloud'), refreshed)
})

await test('refresh without a stored scope asks for --scope', async () => {
  const tokens = { version: 1, tokens: { node1: { cloud: { file: '/state/node1.cloud', exp: future } } } }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const result = await exec({ verb: 'refresh', node: 'node1', kind: 'cloud' }, { io, now, print: out.print })
  assert.equal(result.ok, false)
  assert.match(result.error, /--scope/)
})

await test('rm drops metadata and the token file but keeps the node', async () => {
  const file = '/state/jsrex/tokens/node1.deploy.token'
  const tokens = { version: 1, tokens: { node1: { deploy: { file, scope: ['*'], exp: future, via: 'ssh' } } } }
  const { io, data } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens), [file]: 'secret' })
  const out = captured()
  const result = await exec({ verb: 'rm', node: 'node1', kind: 'deploy' }, { io, now, print: out.print })
  assert.equal(result.ok, true)
  assert.equal(data.has(file), false)
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.equal(meta.tokens.node1, undefined)
  assert.ok(data.has('/cfg/jsrex/nodes.json'))
})

await test('rm ignores a missing token file', async () => {
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify({ version: 1, tokens: {} }) })
  const out = captured()
  const result = await exec({ verb: 'rm', node: 'node1', kind: 'cloud' }, { io, now, print: out.print })
  assert.equal(result.ok, true)
})

await test('path prints the recorded file or the configured path', async () => {
  const recorded = '/custom/node1.cloud.token'
  const tokens = { version: 1, tokens: { node1: { cloud: { file: recorded, scope: ['cloud:read'], exp: future } } } }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const found = await exec({ verb: 'path', node: 'node1', kind: 'cloud' }, { io, now, print: out.print })
  assert.equal(found.ok, true)
  assert.equal(found.path, recorded)
  const missing = await exec({ verb: 'path', node: 'node1', kind: 'read' }, { io, now, print: out.print })
  assert.equal(missing.path, '/state/jsrex/tokens/node1.read.token')
})

await test('rm removes a secret-backed token from the store', async () => {
  const secret = 'node:node1:cloud'
  const tokens = { version: 1, tokens: { node1: { cloud: { secret, scope: ['cloud:read'], exp: future, via: 'ssh' } } } }
  const secrets = memory()
  secrets.values.set(secret, 'jwt')
  const { io, data } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const result = await exec({ verb: 'rm', node: 'node1', kind: 'cloud' }, { io, secrets, now, print: out.print })
  assert.equal(result.ok, true)
  assert.equal(secrets.values.has(secret), false)
  const meta = JSON.parse(data.get('/state/jsrex/tokens.json'))
  assert.equal(meta.tokens.node1, undefined)
})

await test('path points at the secrets store for a store-backed token', async () => {
  const tokens = { version: 1, tokens: { node1: { cloud: { secret: 'node:node1:cloud', scope: ['cloud:read'], exp: future } } } }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const found = await exec({ verb: 'path', node: 'node1', kind: 'cloud' }, { io, now, print: out.print })
  assert.equal(found.ok, true)
  assert.equal(found.path, '/state/jsrex/secrets.json')
})

await test('list reports store-backed tokens without a value', async () => {
  const tokens = { version: 1, tokens: { node1: { cloud: { secret: 'node:node1:cloud', scope: ['cloud:read'], exp: future, via: 'ssh' } } } }
  const { io } = fake({ ...nodes_file(), '/state/jsrex/tokens.json': JSON.stringify(tokens) })
  const out = captured()
  const result = await exec({ verb: 'list', json: true }, { io, now, print: out.print })
  assert.equal(result.ok, true)
  const rows = JSON.parse(out.lines[0])
  assert.equal(rows[0].source, 'ssh')
  assert.equal(rows[0].secret, 'node:node1:cloud')
  assert.equal(rows[0].value, undefined)
})

await test('unknown node is rejected with the configured names', async () => {
  const { io } = fake(nodes_file())
  const out = captured()
  const result = await exec({ verb: 'path', node: 'nope', kind: 'cloud' }, { io, now, print: out.print })
  assert.equal(result.ok, false)
  assert.match(result.error, /unknown node/)
  assert.match(result.error, /dev, node1/)
})
