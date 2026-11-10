import { acmeCertificate } from './acme.js'
import { localCertificate } from './local-tls.js'
import { trustLocalCa, untrustLocalCa } from './trust.js'

const LOCAL = 'local'
const ACME = 'acme'
const OFF = 'off'
const CERT = 'cert'
const AUTO = 'auto'
const LOOPBACK = new Set(['localhost', '127.0.0.1', '::1', '[::1]'])
const BIND = new Set(['0.0.0.0', '::', '[::]'])

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const unique = (values) => [...new Set(values.map(String).map((value) => value.trim()).filter(Boolean))]

const acme_config = (value) => {
  if (Array.isArray(value)) return { names: value }
  if (value === true) return {}
  return is_object(value) ? value : {}
}

const names_of = (options, chosen) => {
  const explicit = [...(options.names ?? []), ...(options.domains ?? [])]
  const acme = chosen.names ?? options.acme?.names
  const host = options.host != null && !BIND.has(options.host) ? [options.host] : []
  const loopback = chosen.provider === LOCAL ? [...LOOPBACK] : []
  return unique([...loopback, ...explicit, ...(Array.isArray(acme) ? acme : []), ...host])
}

const shorthand = (value) => {
  if (value == null || value === false) return null
  if (typeof value === 'string') {
    if (value === OFF || value === 'none' || value === 'plain') return { provider: OFF }
    if (value === LOCAL || value === 'https') return { provider: LOCAL }
    if (value === ACME) return { provider: ACME }
    if (value === AUTO) return { provider: AUTO }
    throw new Error(`serve: unknown tls provider ${JSON.stringify(value)}`)
  }
  if (Array.isArray(value)) return { provider: CERT, tls: value }
  if (!is_object(value)) throw new Error('serve: tls must be a provider, an object or an array')
  if (value.provider != null) return value
  if (value.cert != null || value.certPath != null) return { provider: CERT, tls: value }
  return { provider: LOCAL, ...value }
}

export const tls_provider = (options = {}) => provider_of(options)

const provider_of = (options) => {
  const explicit = shorthand(options.tls)
  if (explicit !== null) return explicit
  if (options.acme != null && options.acme !== false) return { provider: ACME, ...acme_config(options.acme) }
  if (options.trust != null && options.trust !== false) return { provider: LOCAL }
  if (options.https === true) return { provider: LOCAL }
  return { provider: OFF }
}

const auto_provider = (options) => {
  const names = names_of(options, { provider: ACME })
  return names.some((name) => !LOOPBACK.has(name)) ? ACME : LOCAL
}

const scope_of = (options, chosen) => {
  const value = chosen.trustScope ?? options.trustScope ?? options.trust ?? chosen.trust
  return value === 'system' || value === 'user' ? value : 'user'
}

const trust_of = async (options, chosen, dir) => {
  if (options.untrust === true || chosen.untrust === true) {
    return { removed: true, ...(await untrustLocalCa({ dir, scope: scope_of(options, chosen) })) }
  }
  const wants = options.trust != null && options.trust !== false
  if (wants || chosen.trust === true || typeof chosen.trust === 'string') {
    return trustLocalCa({ dir, scope: scope_of(options, chosen) })
  }
  return null
}

const local_tls = async (options, chosen) => {
  const issued = await localCertificate({
    dir: chosen.dir ?? options.tlsDir,
    names: names_of(options, chosen),
    force: options.renew === true || chosen.renew === true,
  })
  const trust = await trust_of(options, chosen, issued.dir)
  return {
    tls: issued.tls,
    source: 'local',
    names: issued.names,
    caPath: issued.caPath,
    reissued: issued.reissued,
    trust,
  }
}

const acme_tls = async (options, chosen) => {
  if (options.trust === true || options.untrust === true) {
    throw new Error('serve: trust/untrust only apply to the local CA, not ACME')
  }
  const { provider, ...config } = chosen
  const names = names_of(options, chosen)
  if (names.length === 0) throw new Error('serve: --acme needs a domain (or an acme.names list)')
  const result = await acmeCertificate({
    ...config,
    names,
    dir: config.dir ?? options.tlsDir,
    force: options.renew === true || config.force === true,
  })
  return { tls: result.tls, source: 'acme', names: result.names, acme: result }
}

export async function resolve_tls(options) {
  const chosen = provider_of(options)
  if (chosen.provider === OFF) {
    const trust = options.untrust === true ? await untrustLocalCa({ dir: options.tlsDir }) : null
    return { tls: null, source: 'plain', trust }
  }
  if (chosen.provider === CERT) return { tls: chosen.tls, source: 'configured' }
  const provider = chosen.provider === AUTO ? auto_provider(options) : chosen.provider
  if (provider === LOCAL) return local_tls(options, { ...chosen, provider })
  if (provider === ACME) return acme_tls(options, { ...chosen, provider })
  throw new Error(`serve: unknown tls provider ${JSON.stringify(chosen.provider)}`)
}
