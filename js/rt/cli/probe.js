import { env, readFile } from '../io.js'
import { fetch, serve, upgrade } from '../http.js'
import { Response } from '../net/response.js'
import { WebSocket } from '../net/websocket.js'
import { bridge, remote_session } from '../probe/bridge.js'
import { create_config } from './config.js'
import { refresh_node_token, refresh_then_retry, should_refresh_token } from './probe-auth.js'

const DEFAULT_ROOT = '/_deploy'
const DEFAULT_TTL = 60_000
const WATCH_INTERVAL = 2_000
const PROBE_KIND = 'x-jsrex-kind'
const PROBE = 'probe'

const as_empty = () => ''
const origin_of = (endpoint) => new URL(endpoint).origin
const auth_headers = (token) => ({ authorization: 'Bearer ' + token })
const announce_refresh = (name) => console.error('probe: refreshed deploy token for ' + name)

const explicit_token = async (options) => {
  if (options.token) return options.token
  if (options.tokenFile) return (await readFile(options.tokenFile, { encoding: 'utf8' })).trim()
  if (options.tokenEnv) {
    const value = env(options.tokenEnv)
    if (!value) throw new Error('probe: env ' + options.tokenEnv + ' is empty')
    return value
  }
  throw new Error('probe: --token, --token-file or --token-env is required')
}

const node_token = async (options, config, loaded, name) => {
  const token = await config.resolve_token({ ...options, operation: 'deploy' }, loaded, { name })
  if (token.ok || !should_refresh_token({ ...options, node: name }, token)) return token
  const refreshed = await refresh_node_token(name)
  if (!refreshed.ok) return token
  announce_refresh(name)
  const renewed = await config.resolve_token({ ...options, operation: 'deploy' }, loaded, { name })
  return renewed.ok ? renewed : token
}

const node_context = async (options) => {
  const config = create_config()
  const loaded = await config.load()
  if (!loaded.ok) throw new Error('probe: ' + loaded.error)
  const resolved = config.resolve_node(options, loaded, 'deploy')
  if (!resolved.ok) throw new Error('probe: ' + resolved.message)
  const token = await node_token(options, config, loaded, resolved.name)
  if (!token.ok) throw new Error('probe: ' + token.message + ' (run jsrex token mint ' + resolved.name + ')')
  return {
    endpoint: resolved.url + (options.root ?? resolved.root),
    token: token.token,
    node: resolved.name,
    renew: () => config.resolve_token({ ...options, operation: 'deploy' }, loaded, { name: resolved.name }),
  }
}

const endpoint_context = async (options) => {
  if (options.node != null || !options.to) return node_context(options)
  const to = String(options.to).replace(/\/+$/, '')
  return { endpoint: to + (options.root ?? DEFAULT_ROOT), token: await explicit_token(options) }
}

const failure = async (response) => {
  const text = await response.text().catch(as_empty)
  const error = new Error('probe failed: ' + response.status + ' ' + text)
  error.status = response.status
  return error
}

const inject = async (context, payload) => {
  const response = await fetch(context.endpoint, {
    method: 'POST',
    headers: { ...auth_headers(context.token), 'content-type': 'application/json', [PROBE_KIND]: PROBE },
    body: JSON.stringify(payload),
  })
  if (!response.ok) throw await failure(response)
  return response.json()
}

const inject_with_auth = async (options, context, payload) => {
  let token = context.token
  const attempt = () => inject({ endpoint: context.endpoint, token }, payload)
  const refresh = async () => {
    const refreshed = await refresh_node_token(context.node)
    if (!refreshed.ok) return refreshed
    const renewed = await context.renew()
    if (!renewed.ok) return renewed
    token = renewed.token
    announce_refresh(context.node)
    return renewed
  }
  const result = await refresh_then_retry({ ...options, node: context.node }, attempt, refresh)
  if (result instanceof Error) throw result
  return result
}

const probe_url = (context, path) => new URL(path, origin_of(context.endpoint)).toString()

const read = async (context, path) => {
  const response = await fetch(probe_url(context, path))
  if (!response.ok) throw await failure(response)
  return response.json()
}

const bar = (percent, width) => {
  const filled = Math.max(0, Math.min(width, Math.round((Number(percent) / 100) * width)))
  return '█'.repeat(filled) + '░'.repeat(width - filled)
}

const duration = (ms) => {
  const seconds = Math.floor(ms / 1000)
  const d = Math.floor(seconds / 86400)
  const h = Math.floor((seconds % 86400) / 3600)
  const m = Math.floor((seconds % 3600) / 60)
  return d ? d + 'd ' + h + 'h' : h ? h + 'h ' + m + 'm' : m ? m + 'm ' + (seconds % 60) + 's' : seconds + 's'
}

const render_status = (report) => {
  const lines = [
    ' jsrex — status',
    ' TARGET   ' + (report.probe ?? '') + '   exp ' + Math.max(0, Math.round((report.expires - Date.now()) / 1000)) + 's',
    ' UPTIME   ' + duration(report.uptime ?? 0),
    ' TICKS    ' + (report.ticks ?? 0),
    ' RING     in-flight ' + (report.inFlightOps ?? 0) + '   conns ' + (report.connections ?? 0),
    ' CELLS    ' + (report.cells ?? 0),
    ' APPS     ' + (report.apps.length === 0 ? '(none)' : ''),
    ...report.apps.map((app) => '          ' + app.host + '  ' + (app.version ?? '')),
  ]
  console.log('\x1b[2J\x1b[H' + lines.join('\n'))
}

const render_health = (report) => {
  const lines = [
    ' jsrex — health',
    ' VERDICT  ' + (report.ok ? 'ok' : 'degraded') + '   ' + bar(report.checks.filter((c) => c.ok).length * 100 / Math.max(1, report.checks.length), 20),
    ...report.checks.map((check) => '          ' + (check.ok ? '✓' : '✗') + ' ' + check.name),
  ]
  console.log(lines.join('\n'))
}

const watch = async (context, path, render) => {
  for (;;) {
    const report = await read(context, path)
    render(report)
    await new Promise((resolve) => setTimeout(resolve, WATCH_INTERVAL))
  }
}

const run_report = async (options, name) => {
  const context = await endpoint_context(options)
  const body = { probe: name, ttl: options.ttl, once: options.watch !== true }
  const injected = await inject_with_auth(options, context, body)
  if (options.watch) return watch(context, injected.path, name === 'health' ? render_health : render_status)
  const report = await read(context, injected.path)
  if (options.json) return console.log(JSON.stringify(report, null, 2))
  return name === 'health' ? render_health(report) : render_status(report)
}

const run_attach = async (options) => {
  const context = await endpoint_context(options)
  const body = { probe: 'debug', app: options.app ?? null, ttl: options.ttl, once: false }
  const injected = await inject_with_auth(options, context, body)
  const target = new URL(injected.path, origin_of(context.endpoint))
  target.protocol = target.protocol === 'https:' ? 'wss:' : 'ws:'
  const remote = target.toString()
  const server = serve({ host: '127.0.0.1', port: options.port }, (request) => {
    const socket = upgrade(request)
    if (socket === null) return Response.text('expected a websocket upgrade\n', { status: 400 })
    queueMicrotask(() => bridge(socket, remote_session(remote, WebSocket)))
    return socket.response
  })
  console.log(' jsrex — attach')
  console.log(' PROBE    ' + injected.path + '   exp ' + Math.max(0, Math.round((injected.expires - Date.now()) / 1000)) + 's')
  console.log(' DEVTOOLS devtools://devtools/bundled/inspector.html?ws=127.0.0.1:' + server.port + '/')
  console.log(' ctrl-c detaches; the session is dropped and the route expires')
  return server
}

const options = globalThis.__jsrexProbe
if (!options) throw new Error('probe: __jsrexProbe is not set')

if (options.verb === 'health') await run_report(options, 'health')
else if (options.verb === 'status') await run_report(options, 'status')
else if (options.verb === 'attach') await run_attach(options)
else throw new Error('probe: unknown verb ' + options.verb)
