const COOKIE_OCTET = /^[\x21\x23-\x2B\x2D-\x3A\x3C-\x5B\x5D-\x7E]*$/
const NAME_SEPARATORS = /[;,\s=]/
const FORBIDDEN_NAMES = new Set(['__proto__', 'constructor', 'prototype'])

const split = (header) => {
  const parts = []
  let start = 0
  let quoted = false
  let escaped = false
  for (let i = 0; i < header.length; i += 1) {
    const ch = header[i]
    if (escaped) {
      escaped = false
      continue
    }
    if (quoted && ch === '\\') {
      escaped = true
      continue
    }
    if (ch === '"') {
      quoted = !quoted
      continue
    }
    if (ch === ';' && !quoted) {
      parts.push(header.slice(start, i))
      start = i + 1
    }
  }
  parts.push(header.slice(start))
  return parts
}

const unquote = (value) => {
  if (value.length < 2 || value[0] !== '"' || value[value.length - 1] !== '"') return value
  return value.slice(1, -1).replace(/\\(["\\])/g, '$1')
}

const quote = (value) => {
  const text = String(value ?? '').replace(/[\x00-\x1F\x7F]/g, '')
  if (COOKIE_OCTET.test(text)) return text
  return '"' + text.replace(/\\/g, '\\\\').replace(/"/g, '\\"') + '"'
}

const sameSite = (value) => {
  if (typeof value !== 'string') return null
  const normalized = value.toLowerCase()
  if (normalized === 'strict') return 'Strict'
  if (normalized === 'lax') return 'Lax'
  if (normalized === 'none') return 'None'
  return null
}

const expiresAt = (value) => {
  if (value instanceof Date) return Number.isNaN(value.getTime()) ? null : value.toUTCString()
  return typeof value === 'string' && value !== '' ? value : null
}

/** Parse a `Cookie` header into a plain object; malformed parts are skipped. */
export function parseCookies(header) {
  const cookies = {}
  if (typeof header !== 'string' || header === '') return cookies
  for (const part of split(header)) {
    const text = part.trim()
    if (text === '') continue
    const equals = text.indexOf('=')
    if (equals <= 0) continue
    const name = text.slice(0, equals).trim()
    if (name === '' || FORBIDDEN_NAMES.has(name)) continue
    if (Object.prototype.hasOwnProperty.call(cookies, name)) continue
    cookies[name] = unquote(text.slice(equals + 1).trim())
  }
  return cookies
}

/** Serialize one `Set-Cookie` value with the standard attributes. */
export function serializeCookie(name, value, options = {}) {
  const key = String(name ?? '').trim()
  if (key === '' || NAME_SEPARATORS.test(key)) return ''
  const parts = [key + '=' + quote(value)]
  if (typeof options.path === 'string' && options.path !== '') parts.push('Path=' + options.path)
  if (typeof options.domain === 'string' && options.domain !== '') parts.push('Domain=' + options.domain)
  const maxAge = options.maxAge ?? options['max-age']
  if (maxAge !== undefined && maxAge !== null && maxAge !== '' && Number.isFinite(Number(maxAge))) {
    parts.push('Max-Age=' + Math.floor(Number(maxAge)))
  }
  const expires = expiresAt(options.expires)
  if (expires !== null) parts.push('Expires=' + expires)
  if (options.httpOnly === true) parts.push('HttpOnly')
  if (options.secure === true) parts.push('Secure')
  const mode = sameSite(options.sameSite)
  if (mode !== null) parts.push('SameSite=' + mode)
  return parts.join('; ')
}
