import { test, assert } from 'test:runner'
import { normalizeTls } from '../rt/http/tls.js'

const calls = []
globalThis.__jsrexIsWorker = false
globalThis.core = {
  op(name, ...args) {
    calls.push({ name, args })
    if (name === 'op_http_serve') return { id: 1, port: 8443 }
    return undefined
  },
}


await test('an inline CA normalizes to clientCa + required', () => {
  const tls = normalizeTls({
    certPath: '/srv/cert.pem',
    keyPath: '/srv/key.pem',
    clientAuth: { ca: 'CA-PEM', required: true },
  })
  assert.deepEqual(tls, {
    identities: [],
    default: { certPath: '/srv/cert.pem', keyPath: '/srv/key.pem' },
    reload: false,
    clientCa: 'CA-PEM',
    clientAuth: 'required',
  })
})

await test('a CA path normalizes to clientCaPath + optional', () => {
  const tls = normalizeTls({
    certPath: '/srv/cert.pem',
    keyPath: '/srv/key.pem',
    clientAuth: { caPath: '/srv/clients.pem', required: false },
  })
  assert.equal(tls.clientCaPath, '/srv/clients.pem')
  assert.equal(tls.clientAuth, 'optional')
  assert.equal(tls.clientCa, undefined)
})

await test('clientAuth survives the identities shape', () => {
  const tls = normalizeTls({
    identities: [{ names: ['a.test'], certPath: '/a.pem', keyPath: '/a.key' }],
    default: { certPath: '/d.pem', keyPath: '/d.key' },
    clientAuth: { caPath: '/ca.pem' },
  })
  assert.equal(tls.clientAuth, 'required')
  assert.equal(tls.clientCaPath, '/ca.pem')
  assert.deepEqual(tls.identities, [{ names: ['a.test'], certPath: '/a.pem', keyPath: '/a.key' }])
})

await test('a mode without a CA is rejected', () => {
  assert.throws(
    () => normalizeTls({ certPath: '/c', keyPath: '/k', clientAuth: {} }),
    /needs ca or caPath/,
  )
})

await test('both ca and caPath are rejected', () => {
  assert.throws(
    () => normalizeTls({ certPath: '/c', keyPath: '/k', clientAuth: { ca: 'x', caPath: 'y' } }),
    /needs ca or caPath/,
  )
})

await test('a non-boolean required is rejected', () => {
  assert.throws(
    () => normalizeTls({ certPath: '/c', keyPath: '/k', clientAuth: { ca: 'x', required: 'yes' } }),
    /required must be a boolean/,
  )
})

await test('serve passes the normalized client-auth fields to the op', async () => {
  const { serve } = await import('../rt/http/serve.js')
  calls.length = 0
  const server = serve(
    {
      host: '127.0.0.1',
      port: 0,
      tls: { certPath: '/c.pem', keyPath: '/k.pem', clientAuth: { caPath: '/ca.pem' } },
    },
    () => null,
  )
  const bound = calls.find((call) => call.name === 'op_http_serve')
  assert.equal(bound.args[0].clientCaPath, '/ca.pem')
  assert.equal(bound.args[0].clientAuth, 'required')
  assert.equal(bound.args[0].certPath, '/c.pem')
  server.close()
})

await test('a cleartext serve still rejects a bad tls clientAuth shape', () => {
  assert.throws(
    () => normalizeTls({ certPath: '/c', keyPath: '/k', clientAuth: { required: true } }),
    /needs ca or caPath/,
  )
})
