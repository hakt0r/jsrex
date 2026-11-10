// rt:http TLS config — normalize a `tls` option into { identities, default, reload, clientAuth }.

/** Normalize one identity entry into `{ names, cert, key }` or `{ names, certPath, keyPath }`. */
export function identitySpec(e, what = 'identity') {
  if (e == null || typeof e !== 'object') {
    throw new TypeError(`rt:http: serve({ tls }): ${what} must be an object`)
  }
  const namesOf = (identity) =>
    identity.names == null ? [] : (Array.isArray(identity.names) ? identity.names : [identity.names]).map(String)
  const hasInline = e.cert != null && e.key != null
  const hasPaths = e.certPath != null && e.keyPath != null
  if (!hasInline && !hasPaths) {
    throw new TypeError(`rt:http: ${what} needs cert+key or certPath+keyPath`)
  }
  const out = { names: namesOf(e) }
  if (hasInline) {
    out.cert = String(e.cert)
    out.key = String(e.key)
  } else {
    out.certPath = String(e.certPath)
    out.keyPath = String(e.keyPath)
  }
  return out
}

/** Normalize a `clientAuth` option into native op fields. */
export function clientAuthSpec(value) {
  if (value == null) return {}
  if (typeof value !== 'object' || Array.isArray(value)) {
    throw new TypeError('rt:http: serve({ tls }): clientAuth must be an object')
  }
  const hasInline = value.ca != null
  const hasPath = value.caPath != null
  if (hasInline === hasPath) {
    throw new TypeError('rt:http: clientAuth needs ca or caPath (exactly one)')
  }
  if (value.required != null && typeof value.required !== 'boolean') {
    throw new TypeError('rt:http: clientAuth.required must be a boolean')
  }
  const out = { clientAuth: value.required === false ? 'optional' : 'required' }
  if (hasInline) out.clientCa = String(value.ca)
  else out.clientCaPath = String(value.caPath)
  return out
}

/**
 * Normalize a `tls` option into `{ identities, default, reload, clientAuth? }`.
 *
 * Accepted shapes:
 *   { cert, key } | { certPath, keyPath }        // single/default identity
 *   [{ names?: [...], cert, key | certPath, keyPath }, …]
 *   { identities: [...], default?: {...}, reload?, clientAuth? }
 *
 * An identity is either inline (`cert`/`key` PEM) or file-backed
 * (`certPath`/`keyPath`); `reload: true` auto-watches the file-backed paths.
 * Names may be exact (`www.example.com`) or wildcard (`*.example.com`).
 * `clientAuth` is `{ ca | caPath, required?: boolean }`; it is ignored by
 * cleartext listeners.
 */
export function normalizeTls(tls) {
  const identity = (e, what) => identitySpec(e, what)
  const asDefault = (id) => ({ cert: id.cert, key: id.key, certPath: id.certPath, keyPath: id.keyPath })

  if (Array.isArray(tls)) {
    const identities = []
    let def = null
    for (const e of tls) {
      const id = identity(e, 'identity')
      if (id.names.length === 0) def = asDefault(id)
      else identities.push(id)
    }
    if (def == null && identities.length === 0) {
      throw new TypeError('rt:http: serve({ tls }): no certificate provided')
    }
    return { identities, default: def, reload: false }
  }

  if (tls && typeof tls === 'object') {
    const reload = tls.reload === true
    const auth = clientAuthSpec(tls.clientAuth)
    if (Array.isArray(tls.identities)) {
      const identities = tls.identities.map((e) => {
        const id = identity(e, 'identity')
        if (id.names.length === 0) throw new TypeError('rt:http: an SNI identity needs at least one name')
        return id
      })
      let def = null
      if (tls.default != null) def = asDefault(identity(tls.default, 'default'))
      else if (tls.cert != null && tls.key != null) def = { cert: String(tls.cert), key: String(tls.key) }
      else if (tls.certPath != null && tls.keyPath != null) def = { certPath: String(tls.certPath), keyPath: String(tls.keyPath) }
      if (identities.length === 0 && def == null) {
        throw new TypeError('rt:http: serve({ tls }): no certificate provided')
      }
      return { identities, default: def, reload, ...auth }
    }
    if (tls.cert != null && tls.key != null) {
      return { identities: [], default: { cert: String(tls.cert), key: String(tls.key) }, reload, ...auth }
    }
    if (tls.certPath != null && tls.keyPath != null) {
      return { identities: [], default: { certPath: String(tls.certPath), keyPath: String(tls.keyPath) }, reload, ...auth }
    }
  }
  throw new TypeError(
    'rt:http: serve({ tls }) must be { cert, key } / { certPath, keyPath }, { identities: [...], default?, reload?, clientAuth? }, or an array of { names?, cert|certPath, key|keyPath }',
  )
}
