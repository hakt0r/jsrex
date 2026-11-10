// rt:deploy auth — Ed25519 (EdDSA) deploy tokens with host scopes.
//
// A deploy token is a compact JWT signed with Ed25519. The signing key never
// touches the node; the node holds public JWKs. The token says which hosts it
// may deploy (exact, `*.suffix`, or `*`), when it was issued, and when it
// expires. This is the femta `access` shape with the gaps closed: `exp` is
// mandatory, `iss`/`aud` are checked when configured, and the key id is carried
// so keys can be rotated without a flag day.

const B64URL = /^[A-Za-z0-9_-]+$/
const DAY = 86_400
const DEFAULT_TTL = 900
const DEFAULT_ISSUER = 'jsrex'

const as_null = () => null
const as_false = () => false
const the_error = (error) => error

export const bearerToken = (request) => {
  const value = String(request.headers.get('authorization') ?? '')
  const match = /^Bearer\s+(.+)$/i.exec(value)
  const token = match ? match[1].trim() : ''
  return token === '' ? null : token
}

/**
 * Authenticate a deploy request against the configured mechanisms.
 *
 * Returns a principal or `null`. Mechanisms are tried in order: Ed25519 JWTs,
 * a caller-supplied `validate(token)`, then a legacy static `token`.
 */
export async function authenticate(request, config) {
  const token = bearerToken(request)
  if (token === null) return null
  const principal = await principal_of(token, config)
  return principal === null ? null : { ...principal, id: token_id(token) }
}

const principal_of = async (token, config) => {
  if (config.keys.length > 0) {
    const claims = await verifyToken(token, config).catch(the_error)
    if (claims !== null && !(claims instanceof Error)) return { kind: 'jwt', ...claims }
    if (config.keysOnly === true) return null
  }
  if (typeof config.validate === 'function') {
    const ok = await Promise.resolve().then(() => config.validate(token)).catch(as_false)
    return ok === true ? { kind: 'validator', scope: ['*'] } : null
  }
  if (typeof config.token === 'string' && config.token !== '') {
    return constant_time_equal(token, config.token) ? { kind: 'static', scope: ['*'] } : null
  }
  return null
}

/**
 * Verify a compact JWT and return its deploy claims, or `null`.
 *
 * Requires `alg === EdDSA`, a valid Ed25519 signature from one of `keys`
 * (preferring `kid`), a numeric `exp`, a non-empty `scope`, and, when set,
 * `iss`/`aud`. `now` and `leeway` are injectable for tests.
 */
export async function verifyToken(token, options = {}) {
  const parts = String(token).split('.')
  if (parts.length !== 3) return null
  const header = await decodeJson(parts[0])
  const payload = await decodeJson(parts[1])
  if (header === null || payload === null) return null
  if (header.alg !== 'EdDSA') return null
  if (header.typ !== undefined && header.typ !== 'JWT') return null
  const signature = decodeBytes(parts[2])
  if (signature === null) return null
  const signed = encoder().encode(parts[0] + '.' + parts[1])
  const verified = await anyKeyVerifies(normalizeKeys(options.keys), header.kid, signature, signed)
  if (!verified) return null
  const claims = deployClaims(payload, options)
  return claims
}

/**
 * Whether a principal may act on `host`.
 *
 * Static and validator principals are unscoped (`*`). JWT principals match an
 * exact host, a `*.suffix` wildcard, or `*`. Host comparison is case-folded and
 * ignores a trailing dot; ports are rejected rather than silently ignored.
 */
export function scopeAllows(principal, host) {
  if (principal === null || principal === undefined) return false
  if (principal.scope.includes('*')) return true
  const target = normalizeHost(host)
  if (target === null) return false
  return principal.scope.some((scope) => matchesScope(scope, target))
}

/** Generate an Ed25519 deploy key pair as JWKs with a stable `kid`. */
export async function generateDeployKey() {
  const pair = await globalThis.crypto.subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify'])
  const privateJwk = await globalThis.crypto.subtle.exportKey('jwk', pair.privateKey)
  const publicJwk = await globalThis.crypto.subtle.exportKey('jwk', pair.publicKey)
  const kid = 'ed25519-' + String(publicJwk.x).slice(0, 16)
  return {
    kid,
    privateJwk: { ...privateJwk, kid, alg: 'EdDSA' },
    publicJwk: { ...publicJwk, kid, alg: 'EdDSA', use: 'sig' },
  }
}

/** Mint a compact EdDSA JWT for `scope`, valid for `ttl` seconds. */
export async function signDeployToken({
  privateJwk,
  scope,
  cap = null,
  ttl = DEFAULT_TTL,
  issuer = DEFAULT_ISSUER,
  audience,
  jti,
  now = Date.now(),
}) {
  const scopes = normalizeScope(scope)
  if (scopes.length === 0) throw new TypeError('deploy: token needs at least one scope')
  const iat = Math.floor(now / 1000)
  const header = { alg: 'EdDSA', typ: 'JWT', ...(privateJwk.kid ? { kid: privateJwk.kid } : {}) }
  const payload = { iss: issuer, iat, exp: iat + Math.max(1, Math.floor(ttl)), scope: scopes }
  const caps = normalizeCap(cap)
  if (caps.length > 0) payload.cap = caps
  const jti_value = jti === null ? null : jti ?? random_id()
  if (jti_value !== null) payload.jti = String(jti_value)
  if (audience !== undefined) payload.aud = audience
  const body = encodeJson(header) + '.' + encodeJson(payload)
  const key = await globalThis.crypto.subtle.importKey('jwk', privateJwk, { name: 'Ed25519' }, false, ['sign'])
  const signature = await globalThis.crypto.subtle.sign({ name: 'Ed25519' }, key, encoder().encode(body))
  return body + '.' + encodeBytes(new Uint8Array(signature))
}

const deployClaims = (payload, options) => {
  const now = Math.floor((options.now ?? Date.now()) / 1000)
  const leeway = Number.isFinite(options.leeway) ? Math.max(0, options.leeway) : 30
  const maxTtl = Number.isFinite(options.maxTtl) ? Math.max(1, options.maxTtl) : DAY
  if (!Number.isFinite(payload.exp)) return null
  if (now > payload.exp + leeway) return null
  if (Number.isFinite(payload.nbf) && now + leeway < payload.nbf) return null
  if (Number.isFinite(payload.iat) && payload.iat > now + leeway) return null
  if (Number.isFinite(payload.iat) && payload.exp - payload.iat > maxTtl) return null
  const issuer = options.issuer === undefined ? DEFAULT_ISSUER : options.issuer
  if (issuer !== null && payload.iss !== issuer) return null
  if (options.audience !== undefined && !audienceMatches(payload.aud, options.audience)) return null
  const scope = normalizeScope(payload.scope)
  if (scope.length === 0) return null
  return {
    scope,
    cap: normalizeCap(payload.cap),
    exp: payload.exp,
    jti: typeof payload.jti === 'string' ? payload.jti : null,
    sub: typeof payload.sub === 'string' ? payload.sub : null,
  }
}

const anyKeyVerifies = async (keys, kid, signature, signed) => {
  const preferred = kid === undefined ? keys : keys.filter((key) => key.kid === kid || key.kid === undefined)
  const candidates = preferred.length > 0 ? preferred : keys
  for (const jwk of candidates) {
    const ok = await verifiesWith(jwk, signature, signed)
    if (ok) return true
  }
  return false
}

const verifiesWith = (jwk, signature, signed) =>
  globalThis.crypto.subtle
    .importKey('jwk', jwk, { name: 'Ed25519' }, false, ['verify'])
    .then((key) => globalThis.crypto.subtle.verify({ name: 'Ed25519' }, key, signature, signed))
    .catch(as_false)

const normalizeKeys = (keys) => {
  if (keys == null) return []
  const list = Array.isArray(keys) ? keys : Array.isArray(keys.keys) ? keys.keys : [keys]
  return list.filter((key) => key && key.kty === 'OKP' && key.crv === 'Ed25519' && typeof key.x === 'string')
}

/**
 * Whether `principal` may run `cap` (e.g. `diag`). A static token or a
 * `validate()` callback is a node-level secret and already fully trusted; a
 * signed JWT must carry the capability explicitly.
 */
export function capAllows(principal, cap) {
  if (principal === null || principal === undefined) return false
  if (principal.kind !== 'jwt') return true
  return Array.isArray(principal.cap) && principal.cap.includes(cap)
}

export const normalizeKeySet = (keys) => normalizeKeys(keys)

const normalizeCap = (cap) => {
  if (typeof cap === 'string') return cap.split(/[\s,]+/).filter((value) => value !== '')
  if (Array.isArray(cap)) return cap.map(String).filter((value) => value !== '')
  return []
}

const normalizeScope = (scope) => {
  if (typeof scope === 'string') return scope.split(/[\s,]+/).filter((value) => value !== '')
  if (Array.isArray(scope)) return scope.map(String).filter((value) => value !== '')
  return []
}

const normalizeHost = (host) => {
  if (typeof host !== 'string' || host === '') return null
  if (host.includes(':') && !host.startsWith('[')) return null
  return host.toLowerCase().replace(/\.$/, '')
}

const matchesScope = (scope, host) => {
  const value = String(scope).toLowerCase()
  if (value === host) return true
  if (!value.startsWith('*.')) return false
  const suffix = value.slice(1)
  return host.length > suffix.length && host.endsWith(suffix)
}

const audienceMatches = (claim, expected) => {
  if (claim === undefined) return false
  const values = Array.isArray(claim) ? claim : [claim]
  return values.includes(expected)
}

const token_id = (token) => {
  let hash = 2166136261
  for (let index = 0; index < token.length; index += 1) {
    hash ^= token.charCodeAt(index)
    hash = Math.imul(hash, 16777619)
  }
  return 'token-' + (hash >>> 0).toString(36)
}

const random_id = () => {
  const bytes = new Uint8Array(16)
  globalThis.crypto.getRandomValues(bytes)
  let text = ''
  for (const byte of bytes) text += byte.toString(16).padStart(2, '0')
  return text
}

const constant_time_equal = (left, right) => {
  const a = encoder().encode(left)
  const b = encoder().encode(right)
  if (a.length !== b.length) return false
  let difference = 0
  for (let index = 0; index < a.length; index += 1) difference |= a[index] ^ b[index]
  return difference === 0
}

const decodeJson = (segment) =>
  Promise.resolve()
    .then(() => JSON.parse(new TextDecoder().decode(decodeBytes(segment))))
    .catch(as_null)

const decodeBytes = (segment) => {
  if (!B64URL.test(segment) || segment.length % 4 === 1) return null
  const padded = segment.replaceAll('-', '+').replaceAll('_', '/') + '='.repeat((4 - (segment.length % 4)) % 4)
  const text = globalThis.atob(padded)
  return Uint8Array.from(text, (char) => char.charCodeAt(0))
}

const encodeJson = (value) => encodeBytes(encoder().encode(JSON.stringify(value)))

const encodeBytes = (bytes) => {
  let text = ''
  for (const byte of bytes) text += String.fromCharCode(byte)
  return globalThis.btoa(text).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
}

const encoder = () => new TextEncoder()
