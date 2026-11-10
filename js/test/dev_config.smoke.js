// Smoke test for the dev config/provider helpers. No native op is called: the
// config reader takes an injected io, and the provider resolver is pure.

import { test, assert } from 'test:runner'
import { load_serve_config } from '../rt/dev/config.js'
import { tls_provider } from '../rt/dev/tls.js'
import { hookEnv } from '../rt/acme/challenge-dns.js'

const files = new Map()
const io = {
  env: (name) => (name === 'PWD' ? '/repo/app' : undefined),
  readFile: async (path) => {
    if (!files.has(path)) throw new Error(`not found: ${path}`)
    return files.get(path)
  },
}

files.set(
  '/repo/.jsrex.json',
  JSON.stringify({
    version: 1,
    node: 'node1',
    serve: {
      port: 7000,
      https: true,
      trust: 'user',
      tlsDir: './.state/tls',
      acme: { names: ['app.example.test'], challenge: 'dns-01', hook: './dns-hook' },
    },
  }),
)

test('loads serve config from the repo root and applies overrides', async () => {
  const loaded = await load_serve_config({}, io)
  assert.equal(loaded.port, 7000)
  assert.equal(loaded.https, true)
  assert.equal(loaded.trust, 'user')
  assert.equal(loaded.tlsDir, '/repo/.state/tls')
  assert.deepEqual(loaded.acme.names, ['app.example.test'])
  assert.equal(loaded.acme.hook, '/repo/dns-hook')

  const overridden = await load_serve_config({ port: 9000, tlsDir: '/tmp/x' }, io)
  assert.equal(overridden.port, 9000)
  assert.equal(overridden.tlsDir, '/tmp/x')
  assert.equal(overridden.acme.challenge, 'dns-01')
})

test('falls back to cwd config with no acme block', async () => {
  files.set('/repo/app/.jsrex.json', JSON.stringify({ version: 1, node: 'node1' }))
  const none = await load_serve_config({ port: 1234 }, io)
  assert.equal(none.port, 1234)
  assert.equal(none.acme, undefined)
})

test('rejects a malformed config file', async () => {
  files.set('/repo/app/.jsrex.json', '{ nope')
  await assert.rejects(load_serve_config({}, io), /jsrex\.json/)
})

test('uses an explicit config object over the file', async () => {
  const explicit = await load_serve_config({ config: { serve: { port: 4100 } } }, io)
  assert.equal(explicit.port, 4100)
})

test('tls_provider resolves the provider from options', () => {
  assert.deepEqual(tls_provider({}), { provider: 'off' })
  assert.deepEqual(tls_provider({ https: true }), { provider: 'local' })
  assert.deepEqual(tls_provider({ trust: 'user' }), { provider: 'local' })
  assert.deepEqual(tls_provider({ acme: ['a.test'] }), { provider: 'acme', names: ['a.test'] })
  assert.deepEqual(tls_provider({ tls: 'auto' }), { provider: 'auto' })
  assert.deepEqual(tls_provider({ tls: { certPath: 'a', keyPath: 'b' } }).provider, 'cert')
  assert.deepEqual(tls_provider({ tls: { provider: 'local', trust: 'system' } }).provider, 'local')
  assert.throws(() => tls_provider({ tls: 'nope' }), /unknown tls provider/)
})

test('hookEnv builds certbot-compatible environment', () => {
  assert.deepEqual(hookEnv({ domain: 'a.test', record: '_acme-challenge.a.test', value: 'v', token: 't' }), {
    ACME_CHALLENGE: 'dns-01',
    ACME_DOMAIN: 'a.test',
    ACME_RECORD: '_acme-challenge.a.test',
    ACME_VALUE: 'v',
    ACME_TOKEN: 't',
    ACME_WILDCARD: '',
    CERTBOT_DOMAIN: 'a.test',
    CERTBOT_VALIDATION: 'v',
  })
})
