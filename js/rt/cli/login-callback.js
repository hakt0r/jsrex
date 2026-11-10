const CALLBACK_ORIGIN = 'http://127.0.0.1'
const STATE_BYTES = 18
const SCHEME = 'https://'

export const state_of = () => base64url(random_bytes())

export const callback_url = (host, port, state) =>
  `${SCHEME}${bare_host(host)}/account/cli?port=${port}&state=${encodeURIComponent(state)}`

export const parse_callback = (url, expected_state) => {
  const parsed = to_url(url)
  if (parsed === null) return { ok: false, reason: 'url' }
  if (parsed.pathname !== '/') return { ok: false, reason: 'path' }
  if (parsed.searchParams.get('state') !== expected_state) return { ok: false, reason: 'state' }
  const token = parsed.searchParams.get('token')
  if (token === null || token === '') return { ok: false, reason: 'token' }
  return { ok: true, token, user: parsed.searchParams.get('user') ?? '' }
}

const random_bytes = () => {
  const bytes = new Uint8Array(STATE_BYTES)
  globalThis.crypto.getRandomValues(bytes)
  return bytes
}

const base64url = (bytes) =>
  btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')

const bare_host = (host) => String(host ?? '').replace(/^https?:\/\//, '').replace(/\/+$/, '')

const to_url = (value) => {
  try {
    return new URL(value, CALLBACK_ORIGIN)
  } catch {
    return null
  }
}
