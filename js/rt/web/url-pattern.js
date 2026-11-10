// `URLPattern`, installed at boot by `engine/boot.rs` after `url.js`. Pure JS on
// top of `URL`/`URL.parse`; the pattern-string engine lives in
// `url-pattern-syntax.js`. Deviations from the WHATWG URL Pattern Standard, each
// chosen to stay consistent with jsrex's (looser) `URL`:
//   * canonicalization matches `URL` — pathname/search/hash fixed text is not
//     percent-encoded, so e.g. `/foo bar` stays literal instead of `%20`;
//   * component regexps compile with the `v` (Unicode sets) flag, as the spec
//     mandates (the pinned V8 supports it); an invalid regex throws
//     `SyntaxError` rather than a wrapped `TypeError`;
//   * a bracketed IPv6 literal is not accepted as `hostname` *pattern* text
//     (`new URLPattern({ hostname: "[::1]" })` throws — as it does in Node and
//     V8's URLPattern). An IPv6 URL is matched with `*` or a `:name` group; the
//     captured host is `URL`'s bracketed literal, unvalidated and unnormalized
//     (`[::1]` stays `[::1]`, never `[0:0:0:0:0:0:0:1]`);
//   * a `pathname` array is accepted as an alternation (Node ignores arrays).
function installUrlPattern(globalThis) {
  const URL = globalThis.URL
  const syntax = urlPatternSyntax()
  const COMPONENTS = syntax.COMPONENT_NAMES
  const SPECIAL = syntax.SPECIAL_SCHEMES
  const DEFAULT_PORTS = { ftp: '21', file: '', http: '80', https: '443', ws: '80', wss: '443' }
  const ALL_NULL = {
    protocol: null,
    username: null,
    password: null,
    hostname: null,
    port: null,
    pathname: null,
    search: null,
    hash: null,
  }

  const isSpecialScheme = (scheme) => scheme in DEFAULT_PORTS
  const parseOrNull = (text) => URL.parse(String(text))
  const withoutPrefix = (text, prefix) => (text.startsWith(prefix) ? text.slice(1) : text)
  const withoutSuffix = (text, suffix) => (text.endsWith(suffix) ? text.slice(0, -1) : text)
  const identity = (value) => value

  const canonicalizeProtocol = (value) => {
    if (value === '') return value
    const url = parseOrNull(value + '://dummy.invalid/')
    if (url === null) throw new TypeError('Invalid URL pattern protocol')
    return withoutSuffix(url.protocol, ':')
  }
  const canonicalizeHostname = (value) => {
    if (value === '') return value
    const url = parseOrNull('https://dummy.invalid/')
    url.hostname = value
    return url.hostname
  }
  const canonicalizePathname = (value) => {
    if (value === '') return value
    const leading = value.startsWith('/')
    const url = parseOrNull('https://dummy.invalid/')
    url.pathname = leading ? value : '/-' + value
    return leading ? url.pathname : url.pathname.slice(2)
  }

  function processInit(init, type, current) {
    const result = {}
    for (const name of COMPONENTS) if (current[name] !== null) result[name] = current[name]
    const base = 'baseURL' in init ? parseOrNull(init.baseURL) : null
    if ('baseURL' in init && base === null) throw new TypeError('Invalid URL pattern baseURL')
    if (base !== null) inheritFromBase(init, type, result, base)
    if ('protocol' in init) {
      result.protocol = processComponent(withoutSuffix(String(init.protocol), ':'), type, canonicalizeProtocol)
    }
    if ('username' in init) result.username = processComponent(String(init.username), type, identity)
    if ('password' in init) result.password = processComponent(String(init.password), type, identity)
    if ('hostname' in init) result.hostname = processComponent(String(init.hostname), type, canonicalizeHostname)
    if ('port' in init) {
      result.port = processComponent(String(init.port), type, (value) => canonicalizePort(value, result.protocol))
    }
    if ('pathname' in init) {
      result.pathname = resolvePathname(mergePathname(String(init.pathname), type, base, result), result.protocol ?? '')
    }
    if ('search' in init) result.search = withoutPrefix(processComponent(String(init.search), type, identity), '?')
    if ('hash' in init) result.hash = withoutPrefix(processComponent(String(init.hash), type, identity), '#')
    return result
  }

  const processComponent = (value, type, canonical) => (type === 'pattern' ? value : canonical(value))
  const patternize = (value, type) => (type === 'pattern' ? syntax.escapePatternString(value) : value)
  const canonicalizePort = (
    value,
    protocol,
  ) => (isSpecialScheme(protocol) && DEFAULT_PORTS[protocol] === value ? '' : value)

  function inheritFromBase(init, type, result, base) {
    const parts = baseComponents(base)
    const has = (...names) => names.some((name) => name in init)
    if (!('protocol' in init)) result.protocol = patternize(parts.protocol, type)
    if (type !== 'pattern' && !has('protocol', 'hostname', 'port', 'username')) {
      result.username = patternize(parts.username, type)
    }
    if (type !== 'pattern' && !has('protocol', 'hostname', 'port', 'username', 'password')) {
      result.password = patternize(parts.password, type)
    }
    if (!has('protocol', 'hostname')) result.hostname = patternize(parts.hostname, type)
    if (!has('protocol', 'hostname', 'port')) result.port = parts.port
    if (!has('protocol', 'hostname', 'port', 'pathname')) result.pathname = patternize(parts.pathname, type)
    if (!has('protocol', 'hostname', 'port', 'pathname', 'search')) result.search = patternize(parts.search, type)
    if (!has('protocol', 'hostname', 'port', 'pathname', 'search', 'hash')) result.hash = patternize(parts.hash, type)
  }

  const isAbsolutePathname = (value, type) => {
    if (value === '' || value.startsWith('/')) return value !== ''
    if (type === 'url' || value.length < 2) return false
    return value.startsWith('\\/') || value.startsWith('{/')
  }

  function mergePathname(pathname, type, base, result) {
    if (base === null || isAbsolutePathname(pathname, type)) return pathname
    const basePath = patternize(baseComponents(base).pathname, type)
    const slash = basePath.lastIndexOf('/')
    return slash === -1 ? pathname : basePath.slice(0, slash + 1) + pathname
  }

  const resolvePathname = (
    pathname,
    protocol,
  ) => (protocol === '' || isSpecialScheme(protocol) ? canonicalizePathname(pathname) : pathname)

  function baseComponents(url) {
    return {
      protocol: withoutSuffix(url.protocol, ':'),
      username: url.username,
      password: url.password,
      hostname: url.hostname,
      port: url.port,
      pathname: url.pathname,
      search: withoutPrefix(url.search, '?'),
      hash: withoutPrefix(url.hash, '#'),
    }
  }

  function compileComponent(patternString, options, canonical) {
    const parts = syntax.parsePatternString(patternString, options, canonical)
    const { source, names } = syntax.generateRegexp(parts, options)
    const flags = options.ignoreCase ? 'iv' : 'v'
    return {
      names,
      regexp: new RegExp(source, flags),
      patternString: syntax.generatePatternString(parts, options),
      hasRegExpGroups: parts.some((part) => part.type === 'regexp'),
    }
  }

  function compilePattern(processed, ignoreCase) {
    const base = { ...syntax.DEFAULT_OPTIONS, ignoreCase }
    const pattern = {
      protocol: compileComponent(processed.protocol, base, canonicalizeProtocol),
      username: compileComponent(processed.username, base, identity),
      password: compileComponent(processed.password, base, identity),
      hostname: compileComponent(processed.hostname, { ...syntax.HOSTNAME_OPTIONS, ignoreCase }, canonicalizeHostname),
      port: compileComponent(processed.port, base, identity),
      pathname: compileComponent(processed.pathname, { ...syntax.PATHNAME_OPTIONS, ignoreCase }, canonicalizePathname),
      search: compileComponent(processed.search, base, identity),
      hash: compileComponent(processed.hash, base, identity),
    }
    pattern.hasRegExpGroups = COMPONENTS.some((name) => pattern[name].hasRegExpGroups)
    return pattern
  }

  const specialSchemeFlag = (protocolString) => {
    const component = compileComponent(protocolString, syntax.DEFAULT_OPTIONS, canonicalizeProtocol)
    return SPECIAL.some((scheme) => component.regexp.test(scheme))
  }

  function createOne(input, baseURLString, options) {
    let init = input
    if (typeof input === 'string') {
      init = syntax.parseConstructorString(input, specialSchemeFlag)
      if (baseURLString === null && !('protocol' in init)) throw new TypeError('Relative pattern requires a baseURL')
      if (baseURLString !== null) init.baseURL = baseURLString
    } else if (baseURLString !== null) {
      throw new TypeError('baseURL is not allowed with a URLPatternInit')
    }
    const processed = processInit(init, 'pattern', ALL_NULL)
    for (const name of COMPONENTS) if (!(name in processed)) processed[name] = '*'
    if (isSpecialScheme(processed.protocol) && DEFAULT_PORTS[processed.protocol] === processed.port) processed.port = ''
    return compilePattern(processed, options.ignoreCase === true)
  }

  function matchOne(pattern, input, baseURLString) {
    if (input instanceof URL || (input !== null && typeof input === 'object')) {
      if (baseURLString !== undefined) throw new TypeError('baseURL is not allowed with a URLPatternInit')
      const init = input instanceof URL ? urlToComponents(input) : input
      return matchComponents(pattern, [init], processInit(init, 'url', ALL_NULL))
    }
    const text = String(input ?? '')
    const base = baseURLString === undefined ? undefined : String(baseURLString)
    const inputs = base === undefined ? [text] : [text, base]
    const url = base === undefined ? parseOrNull(text) : URL.parse(text, base)
    return url === null ? null : matchComponents(pattern, inputs, baseComponents(url))
  }

  const urlToComponents = (url) => ({
    protocol: url.protocol,
    username: url.username,
    password: url.password,
    hostname: url.hostname,
    port: url.port,
    pathname: url.pathname,
    search: url.search,
    hash: url.hash,
  })

  function matchComponents(pattern, inputs, values) {
    const result = { inputs }
    for (const name of COMPONENTS) {
      const value = values[name] ?? ''
      const exec = pattern[name].regexp.exec(value)
      if (exec === null) return null
      const groups = {}
      // WebIDL records (URLPatternComponentResult.groups) surface keys sorted.
      pattern[name].names
        .map((group, index) => [group, exec[index + 1]])
        .sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
        .forEach(([group, value]) => {
          groups[group] = value
        })
      result[name] = { input: value, groups }
    }
    return result
  }

  class URLPattern {
    constructor(input = {}, baseOrOptions, maybeOptions) {
      const init = input == null ? {} : input
      let baseURL = null
      let options = {}
      if (typeof baseOrOptions === 'string') {
        baseURL = baseOrOptions
        options = maybeOptions ?? {}
      } else if (baseOrOptions !== undefined) options = baseOrOptions
      this._variants = variantsFor(init, baseURL, options)
    }

    get protocol() {
      return this._variants[0].protocol.patternString
    }
    get username() {
      return this._variants[0].username.patternString
    }
    get password() {
      return this._variants[0].password.patternString
    }
    get hostname() {
      return this._variants[0].hostname.patternString
    }
    get port() {
      return this._variants[0].port.patternString
    }
    get pathname() {
      return this._variants[0].pathname.patternString
    }
    get search() {
      return this._variants[0].search.patternString
    }
    get hash() {
      return this._variants[0].hash.patternString
    }
    get hasRegExpGroups() {
      return this._variants.some((variant) => variant.hasRegExpGroups)
    }

    test(input = {}, baseURL) {
      return this._variants.some((variant) => matchOne(variant, input, baseURL) !== null)
    }

    exec(input = {}, baseURL) {
      for (const variant of this._variants) {
        const result = matchOne(variant, input, baseURL)
        if (result !== null) return result
      }
      return null
    }
  }

  function variantsFor(init, baseURL, options) {
    if (init && !Array.isArray(init) && Array.isArray(init.pathname)) {
      return init.pathname.map((pathname) => createOne({ ...init, pathname }, baseURL, options))
    }
    return [createOne(init, baseURL, options)]
  }

  globalThis.URLPattern = URLPattern
}
installUrlPattern(globalThis)
