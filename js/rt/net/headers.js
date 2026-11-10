// rt:net Headers — an ordered, case-insensitive multimap of HTTP headers.

// A header name is an RFC 9110 token: no separators, no whitespace, no
// non-ASCII. A code-unit scan beats the regex engine on short names, and this
// runs twice per response.
const is_token_byte = (c) =>
  (c >= 0x61 && c <= 0x7a) ||
  (c >= 0x41 && c <= 0x5a) ||
  (c >= 0x30 && c <= 0x39) ||
  c === 0x21 ||
  (c >= 0x23 && c <= 0x27) ||
  (c >= 0x2a && c <= 0x2b) ||
  c === 0x2d ||
  c === 0x2e ||
  (c >= 0x5e && c <= 0x60) ||
  c === 0x7c ||
  c === 0x7e

function checkName(name) {
  const n = String(name)
  for (let i = 0; i < n.length; i++) {
    if (!is_token_byte(n.charCodeAt(i))) throw new TypeError(`invalid header name: ${JSON.stringify(n)}`)
  }
  return n
}

function checkValue(value) {
  const v = String(value)
  for (let i = 0; i < v.length; i++) {
    const c = v.charCodeAt(i)
    if (c === 0 || c === 10 || c === 13) throw new TypeError('invalid header value')
  }
  return v
}

const lower = (name) => String(name).trim().toLowerCase()
const SEPARATORS = { cookie: '; ' }
const combine = (name, values) => values.join(SEPARATORS[lower(name)] ?? ', ')

/**
 * An ordered, case-insensitive multimap of HTTP headers. Mirrors the parts of
 * the standard `Headers` class the runtime needs; lookup is case-insensitive
 * and `Set-Cookie`-style repeats are preserved.
 *
 * A single-entry plain-object initializer (the common `new Response(body,
 * { headers: { 'content-type': … } })`) is kept as one validated pair: no Map,
 * no per-header entry object, and no lowercasing on the response hot path. The
 * map is materialized on the first lookup or mutation.
 */
export class Headers {
  #byName = null
  #pairs = null

  constructor(init) {
    if (init == null) return
    if (init instanceof Headers) {
      for (const [name, value] of init) this.append(name, value)
    } else if (Array.isArray(init)) {
      for (const pair of init) {
        if (!Array.isArray(pair) || pair.length !== 2) throw new TypeError('Headers: expected [name, value] pairs')
        this.append(pair[0], pair[1])
      }
    } else if (typeof init === 'object') {
      const names = Object.keys(init)
      if (names.length === 1) {
        this.#pairs = [[checkName(names[0]), checkValue(init[names[0]])]]
        return
      }
      for (const name of names) this.append(name, init[name])
    } else {
      throw new TypeError('Headers: unsupported initializer')
    }
  }

  append(name, value) {
    const key = lower(checkName(name))
    const map = this.#map()
    let entry = map.get(key)
    if (!entry) {
      entry = { name: String(name), values: [] }
      map.set(key, entry)
    }
    entry.values.push(checkValue(value))
  }

  set(name, value) {
    const key = lower(checkName(name))
    this.#map().set(key, { name: String(name), values: [checkValue(value)] })
  }

  get(name) {
    const entry = this.#map().get(lower(name))
    return entry ? combine(entry.name, entry.values) : null
  }

  has(name) {
    return this.#map().has(lower(name))
  }

  delete(name) {
    return this.#map().delete(lower(name))
  }

  /** All `Set-Cookie` values, unjoined (they must not be comma-combined). */
  getSetCookie() {
    const entry = this.#map().get('set-cookie')
    return entry ? entry.values.slice() : []
  }

  *entries() {
    for (const entry of this.#map().values()) yield [entry.name, combine(entry.name, entry.values)]
  }

  *keys() {
    for (const entry of this.#map().values()) yield entry.name
  }

  *values() {
    for (const entry of this.#map().values()) yield combine(entry.name, entry.values)
  }

  forEach(callback, thisArg) {
    for (const [name, value] of this) callback.call(thisArg, value, name, this)
  }

  [Symbol.iterator]() {
    return this.entries()
  }

  get size() {
    return this.#pairs !== null ? this.#pairs.length : this.#map().size
  }

  /**
   * Append without re-validating. Native request headers come off the wire and
   * are already validated by `httparse`; the JS `Request` uses this when it
   * lazily materializes its `Headers` from the packed native blob.
   */
  appendTrusted(name, value) {
    const key = lower(name)
    const map = this.#map()
    let entry = map.get(key)
    if (!entry) {
      entry = { name: String(name), values: [] }
      map.set(key, entry)
    }
    entry.values.push(value)
  }

  /** `[[name, value], ...]` for the native bridge. */
  toPairs() {
    return [...this.entries()]
  }

  /**
   * Packed `name\0value\0name\0value\0…` for the native bridge. One string
   * instead of an array of per-header pairs, so a response costs one value on
   * the wire rather than a nested array (the value is joined the same way
   * [`entries`](Headers#entries) joins repeats).
   */
  toBlob() {
    let out = ''
    if (this.#pairs !== null) {
      for (const [name, value] of this.#pairs) out += name + '\0' + value + '\0'
      return out
    }
    for (const entry of this.#map().values()) {
      out += entry.name + '\0' + combine(entry.name, entry.values) + '\0'
    }
    return out
  }

  #map() {
    if (this.#byName === null) {
      const map = new Map()
      if (this.#pairs !== null) {
        for (const [name, value] of this.#pairs) {
          const key = lower(name)
          let entry = map.get(key)
          if (!entry) {
            entry = { name, values: [] }
            map.set(key, entry)
          }
          entry.values.push(value)
        }
        this.#pairs = null
      }
      this.#byName = map
    }
    return this.#byName
  }
}
