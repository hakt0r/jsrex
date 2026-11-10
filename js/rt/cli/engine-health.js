import { fetch } from '../http.js'
import { refresh_node_token, refreshable, stale_token } from './probe-auth.js'

const HEALTH = { probe: 'health', ttl: 30_000, once: true }
const PROBE_KIND = 'x-jsrex-kind'
const PROBE = 'probe'
const HEALTH_BUDGET_MS = 60_000
const FIRST_DELAY_MS = 500
const MAX_DELAY_MS = 8_000
const DEFAULT_DEPLOY_ROOT = '/_deploy'
const the_error = (error) => error
const as_empty = () => ''

const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

export const check_health = async (target, deps = {}) => {
  const auth = await resolve_token(target, deps)
  if (!auth.ok) return { status: 'skipped', error: auth.error }
  return retry(target, auth.token, deps)
}

const resolve_token = async (target, deps) => {
  const config = deps.config
  const loaded = deps.loaded
  if (!config || !loaded) return { ok: false, error: 'no config for ' + target.name }
  const token = await config.resolve_token({ operation: 'deploy' }, loaded, { name: target.name })
  if (token.ok) return { ok: true, token: token.token }
  if (!stale_token(token)) return { ok: false, error: token.message }
  const refreshed = await refresh_node_token(target.name)
  if (refreshed?.ok !== true) return { ok: false, error: token.message + ': ' + (refreshed?.error ?? 'refresh failed') }
  return renewed_token(target, deps, token.message)
}

const renewed_token = async (target, deps, fallback) => {
  const renewed = await deps.config.resolve_token({ operation: 'deploy' }, deps.loaded, { name: target.name })
  return renewed.ok ? { ok: true, token: renewed.token } : { ok: false, error: renewed.message ?? fallback }
}

// A restarted node is not immediately reachable: an ACME challenge or a slow bind
// means the first probes get ECONNREFUSED. Wait out the budget instead of calling
// a node unhealthy because it was still starting.
const retry = async (target, token, deps) => {
  const endpoint = deploy_url(target)
  if (endpoint instanceof Error) return { status: 'skipped', error: endpoint.message }
  const state = { token, refreshed: false, last: null }
  const deadline = Date.now() + budget_of(deps)
  let delay = FIRST_DELAY_MS
  for (;;) {
    const result = await probe(endpoint, state.token).catch(the_error)
    if (healthy(result)) return { status: 'healthy' }
    state.last = result
    await maybe_renew(state, result, target, deps)
    const remaining = deadline - Date.now()
    if (remaining <= 0) break
    await sleep(Math.min(delay, remaining))
    delay = Math.min(delay * 2, MAX_DELAY_MS)
  }
  return { status: 'failed', error: message_of(state.last) }
}

const budget_of = (deps) => (Number.isFinite(deps.healthBudgetMs) ? deps.healthBudgetMs : HEALTH_BUDGET_MS)

const healthy = (result) => !(result instanceof Error) && result?.ok === true

const maybe_renew = async (state, result, target, deps) => {
  if (state.refreshed || !(result instanceof Error) || !refreshable(result.status)) return
  const next = await refresh_node_token(target.name)
  if (next?.ok !== true) return
  const renewed = await renewed_token(target, deps, next.error)
  if (renewed.ok !== true) return
  state.token = renewed.token
  state.refreshed = true
}

const probe = async (endpoint, token) => {
  const injected = await inject(endpoint, token)
  if (typeof injected?.path !== 'string') throw new Error('probe response has no path')
  return read(endpoint, injected.path)
}

const inject = async (endpoint, token) => {
  const response = await fetch(endpoint, {
    method: 'POST',
    headers: { ...auth_headers(token), 'content-type': 'application/json', [PROBE_KIND]: PROBE },
    body: JSON.stringify(HEALTH),
  })
  if (!response.ok) throw await failure(response)
  return response.json()
}

const read = async (endpoint, path) => {
  const url = new URL(path, origin_of(endpoint)).toString()
  const response = await fetch(url)
  if (!response.ok) throw await failure(response)
  return response.json()
}

const failure = async (response) => {
  const text = await response.text().catch(as_empty)
  const error = new Error('health probe failed: ' + response.status + ' ' + text)
  error.status = response.status
  return error
}

const deploy_url = (target) => {
  if (typeof target.url !== 'string' || target.url === '') return new Error('node ' + target.name + ' has no url')
  const root = String(target.deploy_root ?? DEFAULT_DEPLOY_ROOT)
  return target.url.replace(/\/+$/, '') + normalize_root(root)
}

const normalize_root = (root) => {
  if (root === '' || root === '/') return ''
  return (root.startsWith('/') ? root : '/' + root).replace(/\/+$/, '')
}

const origin_of = (endpoint) => new URL(endpoint).origin

const message_of = (result) => {
  if (result instanceof Error) return result.message
  return 'health probe reported not ok'
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
