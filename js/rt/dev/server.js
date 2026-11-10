import { serve } from '../http.js'
import { Response } from '../net/response.js'
import { staticHandler } from '../apps/static.js'
import { load_serve_config } from './config.js'
import { load_handler, resolve_target } from './handler.js'
import { resolve_tls } from './tls.js'

const DEFAULT_HOST = '127.0.0.1'
const DEFAULT_PORT = 8000
const ACME_PREFIX = '/.well-known/acme-challenge/'
const DISPLAY_ALL = new Set(['0.0.0.0', '::', '[::]'])
const PUBLIC_DOTS = new Set(['.well-known'])

const text = (request) => new URL(request.url, 'http://dev.local').pathname

const hidden = (part) => part.startsWith('.') && !PUBLIC_DOTS.has(part)

const guard_static = (handler) => (request) => {
  const path = text(request)
  return path.split('/').some(hidden) ? Response.text('Not Found', { status: 404 }) : handler(request)
}

const with_challenge = (handler, challenges) => (request) => {
  const path = text(request)
  if (!path.startsWith(ACME_PREFIX)) return handler(request)
  const key = challenges.get(path.slice(ACME_PREFIX.length))
  return key == null ? Response.text('Not Found', { status: 404 }) : Response.text(key)
}

const display_host = (host) => (DISPLAY_ALL.has(host) ? 'localhost' : host)

const origin = (host, port, tls) =>
  `${tls === null ? 'http' : 'https'}://${display_host(host)}:${port}/`

const authority = (url) => {
  if (String(url).includes('staging')) return 'staging'
  if (String(url).includes('acme-v02')) return 'production'
  return url
}

const report_trust = (trust) => {
  if (trust == null) return
  if (trust.removed === true) console.log(`             untrusted (${trust.method ?? 'local'})`)
  else if (trust.ok === true) console.log(`             trusted (${trust.method})`)
  else console.log(`             trust failed: ${trust.error || 'see the mkcert/certutil output'}`)
}

const report = (state) => {
  const target = state.entry === null ? `static ${state.root}` : state.entry
  console.log(`jsrex serve  ${target}`)
  console.log(`             ${state.url}`)
  if (state.acme) {
    const challenge = state.acme.challenge ?? 'acme'
    console.log(`             acme ${state.acme.names.join(', ')} (${challenge}, ${authority(state.acme.directory)})`)
  }
  if (state.renewAt) console.log(`             renews ${new Date(state.renewAt).toISOString()}`)
  report_trust(state.trust)
  if (state.caPath && state.trust?.ok !== true) console.log(`             trust ${state.caPath}`)
}

const as_port = (value) => {
  const port = Number(value ?? DEFAULT_PORT)
  if (!Number.isInteger(port) || port < 0 || port > 65535) throw new Error(`serve: bad port ${value}`)
  return port
}

export async function createDevServer(options = {}) {
  const settings = await load_serve_config(options)
  const target = await resolve_target(settings)
  const loaded = await load_handler(target.entry)
  const handler = loaded ?? guard_static(staticHandler(target.root))
  const challenges = settings.challenges ?? new Map()
  const secure = await resolve_tls({ ...settings, root: target.root })
  const host = settings.host ?? DEFAULT_HOST
  const tls = secure.tls
  const server = serve({ host, port: as_port(settings.port), tls }, with_challenge(handler, challenges))
  const state = {
    server,
    close: () => server.close(),
    root: target.root,
    entry: target.entry,
    host,
    port: server.port,
    url: origin(host, server.port, tls),
    tls,
    watch: settings.watch === true,
    trust: secure.trust ?? null,
    caPath: secure.caPath ?? null,
    acme: secure.acme?.names
      ? { names: secure.acme.names, directory: secure.acme.directory, challenge: secure.acme.challenge }
      : null,
    renewAt: secure.acme?.renewAt ?? null,
    challenges,
  }
  report(state)
  if (typeof settings.onReady === 'function') await settings.onReady(state)
  return state
}
