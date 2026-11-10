// `URL` / `URLSearchParams`, installed at boot by `engine/boot.rs`. Pure JS, no
// deps. Covers the common cases: absolute http(s)/ws(s)/file URLs, relative
// resolution against a base, and live `searchParams`. `blob:` and non-special
// opaque paths are handled loosely.
function installUrl(globalThis) {
  const encoder = new TextEncoder()
  const decoder = new TextDecoder()
  const SAFE = /[A-Za-z0-9*\-._]/
  const SPECIAL = { http: '80', https: '443', ws: '80', wss: '443', ftp: '21', file: '' }
  const baseString = (base) => (base === undefined ? undefined : String(base))

  const isSafeByte = (byte) => byte < 128 && SAFE.test(String.fromCharCode(byte))

  const formEncode = (text) => {
    let out = ''
    for (const byte of encoder.encode(String(text))) {
      if (byte === 0x20) out += '+'
      else if (isSafeByte(byte)) out += String.fromCharCode(byte)
      else out += '%' + byte.toString(16).padStart(2, '0').toUpperCase()
    }
    return out
  }

  const formDecode = (text) => {
    const bytes = []
    for (let i = 0; i < text.length; i++) {
      const char = text[i]
      if (char === '+') bytes.push(0x20)
      else if (char === '%' && /^[0-9a-fA-F]{2}$/.test(text.slice(i + 1, i + 3))) {
        bytes.push(parseInt(text.slice(i + 1, i + 3), 16))
        i += 2
      } else bytes.push(...encoder.encode(char))
    }
    return decoder.decode(new Uint8Array(bytes))
  }

  class URLSearchParams {
    constructor(init = '') {
      this._entries = []
      this._onChange = null
      if (init == null) return
      if (typeof init === 'string') this._fromString(init.replace(/^\?/, ''))
      else if (init instanceof URLSearchParams) this._entries = init._entries.map((entry) => [...entry])
      else if (typeof init[Symbol.iterator] === 'function') for (const [key, value] of init) this.append(key, value)
      else for (const key of Object.keys(init)) this.append(key, init[key])
    }

    _fromString(text) {
      if (text === '') return
      for (const pair of text.split('&')) {
        const eq = pair.indexOf('=')
        if (eq === -1) this._entries.push([formDecode(pair), ''])
        else this._entries.push([formDecode(pair.slice(0, eq)), formDecode(pair.slice(eq + 1))])
      }
    }

    _changed() {
      if (this._onChange) this._onChange()
    }

    append(name, value) {
      this._entries.push([String(name), String(value)])
      this._changed()
    }

    delete(name) {
      const key = String(name)
      this._entries = this._entries.filter((entry) => entry[0] !== key)
      this._changed()
    }

    get(name) {
      const key = String(name)
      const found = this._entries.find((entry) => entry[0] === key)
      return found ? found[1] : null
    }

    getAll(name) {
      const key = String(name)
      return this._entries.filter((entry) => entry[0] === key).map((entry) => entry[1])
    }

    has(name) {
      const key = String(name)
      return this._entries.some((entry) => entry[0] === key)
    }

    set(name, value) {
      const key = String(name)
      const next = []
      let replaced = false
      for (const entry of this._entries) {
        if (entry[0] !== key) next.push(entry)
        else if (!replaced) {
          next.push([key, String(value)])
          replaced = true
        }
      }
      if (!replaced) next.push([key, String(value)])
      this._entries = next
      this._changed()
    }

    sort() {
      this._entries.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
      this._changed()
    }

    forEach(callback, thisArg) {
      for (const [key, value] of this._entries) callback.call(thisArg, value, key, this)
    }

    *entries() {
      yield* this._entries
    }

    *keys() {
      for (const [key] of this._entries) yield key
    }

    *values() {
      for (const [, value] of this._entries) yield value
    }

    [Symbol.iterator]() {
      return this.entries()
    }

    get size() {
      return this._entries.length
    }

    toString() {
      return this._entries.map(([key, value]) => `${formEncode(key)}=${formEncode(value)}`).join('&')
    }
  }

  const splitTail = (text) => {
    const hash = text.indexOf('#')
    const fragment = hash === -1 ? '' : text.slice(hash)
    const withoutHash = hash === -1 ? text : text.slice(0, hash)
    const mark = withoutHash.indexOf('?')
    const query = mark === -1 ? '' : withoutHash.slice(mark)
    const path = mark === -1 ? withoutHash : withoutHash.slice(0, mark)
    return { path, query, fragment }
  }

  const parseAuthority = (authority) => {
    const at = authority.lastIndexOf('@')
    let userinfo = ''
    let hostport = authority
    if (at !== -1) {
      userinfo = authority.slice(0, at)
      hostport = authority.slice(at + 1)
    }
    const colon = userinfo.indexOf(':')
    const username = colon === -1 ? userinfo : userinfo.slice(0, colon)
    const password = colon === -1 ? '' : userinfo.slice(colon + 1)
    let host = hostport
    let port = ''
    if (hostport.startsWith('[')) {
      const end = hostport.indexOf(']')
      host = hostport.slice(0, end + 1)
      if (hostport[end + 1] === ':') port = hostport.slice(end + 2)
    } else {
      const split = hostport.lastIndexOf(':')
      if (split !== -1) {
        host = hostport.slice(0, split)
        port = hostport.slice(split + 1)
      }
    }
    return { username, password, host, port }
  }

  const normalizePath = (path) => {
    const trailing = path.endsWith('/') && path !== ''
    const segments = []
    for (const segment of path.split('/')) {
      if (segment === '.' || segment === '') continue
      if (segment === '..') segments.pop()
      else segments.push(segment)
    }
    const joined = '/' + segments.join('/')
    return trailing && joined !== '/' ? joined + '/' : joined
  }

  const mergePath = (basePath, relative) => {
    const cut = basePath.lastIndexOf('/')
    return normalizePath((cut === -1 ? '' : basePath.slice(0, cut + 1)) + relative)
  }

  const parseAbsolute = (text, scheme) => {
    const lowerScheme = scheme.toLowerCase()
    const rest = text.slice(scheme.length + 1)
    if (rest.startsWith('//')) {
      const body = rest.slice(2)
      const stop = body.search(/[/?#]/)
      const authority = stop === -1 ? body : body.slice(0, stop)
      const tail = stop === -1 ? '' : body.slice(stop)
      const { path, query, fragment } = splitTail(tail)
      const parts = parseAuthority(authority)
      return finalize({ scheme: lowerScheme, ...parts, path: normalizePath(path), query, fragment })
    }
    const { path, query, fragment } = splitTail(rest)
    return { scheme: lowerScheme, username: '', password: '', host: null, port: '', path, query, fragment }
  }

  const finalize = (parts) => {
    const defaultPort = SPECIAL[parts.scheme]
    if (defaultPort !== undefined) parts.host = parts.host.toLowerCase()
    if (parts.port && parts.port === defaultPort) parts.port = ''
    return parts
  }

  const firstStop = (text, from) => {
    for (let i = from; i < text.length; i++) {
      if (text[i] === '/' || text[i] === '?' || text[i] === '#') return i
    }
    return -1
  }

  const parseRelative = (base, input) => {
    const b = parseAbsolute(base, SCHEME_RE.exec(base)[1])
    if (input.startsWith('//')) {
      const stop = firstStop(input, 2)
      const authority = stop === -1 ? input.slice(2) : input.slice(2, stop)
      const tail = stop === -1 ? '' : input.slice(stop)
      const { path, query, fragment } = splitTail(tail)
      return finalize({ scheme: b.scheme, ...parseAuthority(authority), path: normalizePath(path), query, fragment })
    }
    if (input.startsWith('/')) {
      const { path, query, fragment } = splitTail(input)
      return { ...b, path: normalizePath(path), query, fragment }
    }
    if (input.startsWith('?')) {
      const { query, fragment } = splitTail(input)
      return { ...b, path: b.path, query, fragment }
    }
    if (input.startsWith('#')) return { ...b, fragment: input }
    const { path, query, fragment } = splitTail(input)
    return { ...b, path: mergePath(b.path, path), query, fragment }
  }

  const SCHEME_RE = /^([a-zA-Z][a-zA-Z0-9+.-]*):/

  const parseUrlResult = (input, base) => {
    const match = SCHEME_RE.exec(input)
    if (match) return parseAbsolute(input, match[1])
    if (base === undefined || !SCHEME_RE.test(base)) return null
    return parseRelative(base, input)
  }

  const parseUrl = (input, base) => {
    const parts = parseUrlResult(input, base)
    if (parts === null) throw new TypeError('Invalid URL')
    return parts
  }

  const serialize = (parts) => {
    let out = parts.scheme + ':'
    if (parts.host !== null) {
      out += '//'
      if (parts.username || parts.password) {
        out += parts.username
        if (parts.password) out += ':' + parts.password
        out += '@'
      }
      out += parts.host
      if (parts.port) out += ':' + parts.port
    }
    out += parts.path === '' && parts.host !== null ? '/' : parts.path
    out += parts.query + parts.fragment
    return out
  }

  class URL {
    constructor(input, base) {
      this._parts = parseUrl(String(input), baseString(base))
      this._params = null
    }

    get href() {
      return serialize(this._parts)
    }

    set href(value) {
      this._parts = parseUrl(String(value))
      this._params = null
    }

    get origin() {
      if (this._parts.host === null) return 'null'
      const port = this._parts.port ? ':' + this._parts.port : ''
      return `${this._parts.scheme}://${this._parts.host}${port}`
    }

    get protocol() {
      return this._parts.scheme + ':'
    }

    set protocol(value) {
      const scheme = String(value).replace(/:$/, '')
      this._parts = finalize({ ...this._parts, scheme: scheme.toLowerCase() })
    }

    get username() {
      return this._parts.username
    }

    set username(value) {
      this._parts.username = String(value)
    }

    get password() {
      return this._parts.password
    }

    set password(value) {
      this._parts.password = String(value)
    }

    get host() {
      if (this._parts.host === null) return ''
      return this._parts.port ? `${this._parts.host}:${this._parts.port}` : this._parts.host
    }

    get hostname() {
      return this._parts.host ?? ''
    }

    set hostname(value) {
      this._parts.host = String(value).toLowerCase()
    }

    get port() {
      return this._parts.port
    }

    set port(value) {
      this._parts.port = String(value)
    }

    get pathname() {
      return this._parts.host !== null && this._parts.path === '' ? '/' : this._parts.path
    }

    set pathname(value) {
      this._parts.path = normalizePath(String(value).replace(/^\/*/, '/'))
    }

    get search() {
      return this._parts.query
    }

    set search(value) {
      const text = String(value)
      this._parts.query = text === '' || text === '?' ? '' : '?' + text.replace(/^\?/, '')
      this._params = null
    }

    get hash() {
      return this._parts.fragment
    }

    set hash(value) {
      const text = String(value)
      this._parts.fragment = text === '' || text === '#' ? '' : '#' + text.replace(/^#/, '')
    }

    get searchParams() {
      if (!this._params) {
        this._params = new URLSearchParams(this._parts.query)
        this._params._onChange = () => {
          const encoded = this._params.toString()
          this._parts.query = encoded === '' ? '' : '?' + encoded
        }
      }
      return this._params
    }

    toString() {
      return this.href
    }

    toJSON() {
      return this.href
    }
  }

  URL.canParse = (input, base) => parseUrlResult(String(input), baseString(base)) !== null

  URL.parse = (input, base) => {
    const parts = parseUrlResult(String(input), baseString(base))
    return parts === null ? null : Object.assign(Object.create(URL.prototype), { _parts: parts, _params: null })
  }

  globalThis.URLSearchParams = URLSearchParams
  globalThis.URL = URL
}
installUrl(globalThis)
