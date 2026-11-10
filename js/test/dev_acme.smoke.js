// Smoke test for the dev TLS/ACME JS helpers. The native cert op is mocked;
// this checks option normalization and the JWS shape the ACME client sends.

import { test, assert } from 'test:runner'
import { localCertificate } from '../rt/dev/local-tls.js'
import { public_jwk, sign, thumbprint } from '../rt/acme/jws.js'
import { challengeType } from '../rt/acme.js'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

const b64url_decode = (text) => {
  const padded = text.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (text.length % 4)) % 4)
  return Uint8Array.from(atob(padded), (char) => char.charCodeAt(0))
}

let call = null
globalThis.core = {
  op: (name, ...args) => {
    call = [name, ...args]
    return {
      cert: 'CERT',
      key: 'KEY',
      ca: 'CA',
      certPath: '/tmp/cert.pem',
      keyPath: '/tmp/key.pem',
      caPath: '/tmp/rootCA.pem',
      reissued: true,
    }
  },
}

test('localCertificate normalizes hosts and calls the cert op', async () => {
  const issued = await localCertificate({ dir: '/tmp/dev-tls', host: 'dev.test' })

  assert.equal(call[0], 'op_core_dev_local_cert')
  assert.equal(call[1], '/tmp/dev-tls')
  assert.deepEqual(call[2], ['localhost', '127.0.0.1', '::1', 'dev.test'])
  assert.deepEqual(issued.tls, { cert: 'CERT', key: 'KEY' })
  assert.equal(issued.caPath, '/tmp/rootCA.pem')
  assert.equal(issued.reissued, true)
})

test('JWS signing produces a verifiable ES256 envelope', async () => {
  const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify'])
  const jwk = await crypto.subtle.exportKey('jwk', pair.privateKey)

  assert.equal(public_jwk(jwk).d, undefined)

  const thumb = await thumbprint(jwk)
  assert.match(thumb, /^[A-Za-z0-9_-]+$/)

  const body = await sign(pair.privateKey, jwk, {
    url: 'https://ca.test/new-order',
    payload: { identifiers: [{ type: 'dns', value: 'dev.test' }] },
    nonce: 'nonce-1',
    kid: null,
  })
  const message = JSON.parse(body)
  const header = JSON.parse(decoder.decode(b64url_decode(message.protected)))

  assert.equal(header.alg, 'ES256')
  assert.equal(header.nonce, 'nonce-1')
  assert.equal(header.url, 'https://ca.test/new-order')
  assert.equal(header.kid, undefined)
  assert.deepEqual(header.jwk, public_jwk(jwk))
  assert.deepEqual(JSON.parse(decoder.decode(b64url_decode(message.payload))), {
    identifiers: [{ type: 'dns', value: 'dev.test' }],
  })

  const signed = `${message.protected}.${message.payload}`
  const valid = await crypto.subtle.verify(
    { name: 'ECDSA', hash: 'SHA-256' },
    pair.publicKey,
    b64url_decode(message.signature),
    encoder.encode(signed),
  )
  assert.equal(valid, true)
})

test('challengeType picks the challenge for names and options', () => {
  assert.equal(challengeType(['a.test']), 'http-01')
  assert.equal(challengeType(['*.a.test']), 'dns-01')
  assert.equal(challengeType(['a.test'], { hook: '/tmp/hook' }), 'dns-01')
  assert.equal(challengeType(['*.a.test'], { challenge: 'http-01' }), 'http-01')
  assert.equal(challengeType(['a.test'], { challenge: { type: 'dns-01' } }), 'dns-01')
})
