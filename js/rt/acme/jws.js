import { b64url, json64 } from './base64.js'

const ALGORITHM = { name: 'ECDSA', hash: 'SHA-256' }
const encoder = new TextEncoder()

export const public_jwk = (jwk) => ({ crv: jwk.crv, kty: jwk.kty, x: jwk.x, y: jwk.y })

const canonical = (jwk) => JSON.stringify(public_jwk(jwk))

export const thumbprint = async (jwk) => {
  const digest = await crypto.subtle.digest('SHA-256', encoder.encode(canonical(jwk)))
  return b64url(new Uint8Array(digest))
}

export async function sign(key, jwk, { url, payload, nonce, kid }) {
  const header = { alg: 'ES256', nonce, url }
  if (kid) header.kid = kid
  else header.jwk = public_jwk(jwk)
  const protected64 = json64(header)
  const payload64 = payload == null ? '' : json64(payload)
  const signature = await crypto.subtle.sign(ALGORITHM, key, encoder.encode(`${protected64}.${payload64}`))
  return JSON.stringify({
    protected: protected64,
    payload: payload64,
    signature: b64url(new Uint8Array(signature)),
  })
}
