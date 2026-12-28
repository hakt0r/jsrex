// auth — MIT-MAGIC-COOKIE-1 lookup from an Xauthority file for the client
// setup block. Parsing lives in the server's pure xauth module; this layer
// selects the cookie for a display and builds the setup auth record.

import { find_cookie, parse_xauth } from './server/protocol/xauth.js'

export const COOKIE_NAME = 'MIT-MAGIC-COOKIE-1'

const SOCKET_PATTERN = /\/X(\d+)$/
const DISPLAY_PATTERN = /^(?:unix\/)?([^:]*):(\d+)(?:\.\d+)?$/
const encoder = new TextEncoder()

const as_bytes = (value) => {
  if (value instanceof Uint8Array) return value
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  if (value === null || value === undefined) return null
  if (typeof value === 'string') return encoder.encode(value)
  return Uint8Array.from(value)
}

export const display_number = (display, socket) => {
  const from_display = DISPLAY_PATTERN.exec(String(display ?? ''))
  if (from_display !== null) return from_display[2]
  const from_socket = SOCKET_PATTERN.exec(String(socket ?? ''))
  return from_socket === null ? '0' : from_socket[1]
}

export const cookie_from_xauthority = (bytes, display, socket) => {
  const raw = as_bytes(bytes)
  if (raw === null || raw.length === 0) return null
  const entries = parse_xauth(raw)
  const cookie = find_cookie(entries, display_number(display, socket))
  if (cookie === null || cookie.data.length === 0) return null
  return { name: cookie.name || COOKIE_NAME, data: cookie.data }
}

export const xauthority_path = (read_env = () => undefined) => {
  const explicit = read_env('XAUTHORITY')
  if (typeof explicit === 'string' && explicit.trim() !== '') return explicit.trim()
  const home = read_env('HOME') ?? '/'
  return `${home}/.Xauthority`
}

export const normalize_auth = (auth) => {
  if (auth === null || auth === undefined || auth === false) return null
  if (typeof auth === 'object' && !ArrayBuffer.isView(auth) && !(auth instanceof Uint8Array) && !(auth instanceof ArrayBuffer)) {
    const data = as_bytes(auth.data)
    if (data === null || data.length === 0) return null
    return { name: typeof auth.name === 'string' && auth.name !== '' ? auth.name : COOKIE_NAME, data }
  }
  const data = as_bytes(auth)
  return data === null || data.length === 0 ? null : { name: COOKIE_NAME, data }
}

export const load_auth = async ({
  auth, xauthority, display, socket, env: read_env, read_file, require_auth = false,
} = {}) => {
  if (auth === false) return require_auth ? new Error('x11: authentication is required but disabled') : null
  const missing = (reason) => new Error(reason)
  const provided = normalize_auth(auth)
  if (provided !== null) return provided
  if (auth !== undefined && auth !== null && auth !== false) return missing('x11: invalid MIT-MAGIC-COOKIE-1 auth record')
  const bytes_input = xauthority instanceof Uint8Array || xauthority instanceof ArrayBuffer || ArrayBuffer.isView(xauthority)
  if (bytes_input) {
    const cookie = cookie_from_xauthority(xauthority, display, socket)
    return cookie === null ? missing(`x11: no MIT-MAGIC-COOKIE-1 entry for display ${display_number(display, socket)}`) : cookie
  }
  const explicit_env = typeof read_env === 'function' ? read_env('XAUTHORITY') : undefined
  const explicit_env_path = typeof explicit_env === 'string' && explicit_env.trim() !== '' ? explicit_env.trim() : null
  const explicit_path = typeof xauthority === 'string' && xauthority.trim() !== '' ? xauthority.trim() : null
  if (explicit_path === null && explicit_env_path === null && typeof read_file !== 'function') {
    return require_auth ? missing('x11: no MIT-MAGIC-COOKIE-1 credentials available') : null
  }
  if (typeof read_file !== 'function') {
    return require_auth ? missing('x11: no file reader is available for Xauthority') : null
  }
  const path = explicit_path ?? explicit_env_path ?? xauthority_path(read_env ?? (() => undefined))
  if (path === '') {
    return require_auth ? missing('x11: Xauthority path is empty') : null
  }
  const bytes = await Promise.resolve().then(() => read_file(path)).catch((error) => error)
  if (bytes === null || bytes === undefined || bytes instanceof Error) {
    if (explicit_path !== null || explicit_env_path !== null || require_auth) {
      const reason = bytes instanceof Error ? bytes.message : 'unreadable'
      return missing(`x11: cannot read Xauthority ${path}: ${reason}`)
    }
    return null
  }
  const cookie = cookie_from_xauthority(bytes, display, socket)
  if (cookie === null && (explicit_path !== null || explicit_env_path !== null || require_auth)) {
    return missing(`x11: no MIT-MAGIC-COOKIE-1 entry for display ${display_number(display, socket)} in ${path}`)
  }
  return cookie
}
