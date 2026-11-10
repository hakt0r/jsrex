import { run as token_run } from './token.js'

const noop = () => {}
const the_error = (error) => error
const DEPLOY_KIND = 'deploy'
const NO_RECORD = /^no \w+ token for /

const token_deps = (deps) => ({ io: deps.io, secrets: deps.secrets, run: deps.run, now: deps.now, print: noop })
const error_of = (result) => result?.error ?? 'token refresh failed'
const missing_record = (result) => NO_RECORD.test(String(result?.error ?? ''))

const execute = async (run, options, deps) => {
  const result = await run(options, deps).catch(the_error)
  return result instanceof Error ? { ok: false, error: result.message } : result
}

const refresh_result = (result) => (result?.ok === true ? result : { ok: false, error: error_of(result) })

export const refreshable = (status) => status === 401 || status === 403

export const explicit_credential = (options = {}) =>
  Boolean(options.token || options.tokenFile || options.tokenEnv)

export const node_credential = (options = {}) => options.node != null && !explicit_credential(options)

export const stale_token = (result) => result?.code === 'expired' || result?.code === 'missing'

export const should_refresh_token = (options, result) => node_credential(options) && stale_token(result)

export const refresh_node_token = async (name, deps = {}) => {
  const run = deps.token_run ?? token_run
  const refreshed = await execute(run, { verb: 'refresh', node: name, kind: DEPLOY_KIND }, token_deps(deps))
  if (refreshed?.ok === true || !missing_record(refreshed)) return refresh_result(refreshed)
  const minted = await execute(run, { verb: 'mint', node: name, preset: DEPLOY_KIND }, token_deps(deps))
  return refresh_result(minted)
}

export const refresh_then_retry = async (options, attempt, refresh) => {
  if (!node_credential(options)) return attempt().catch(the_error)
  const first = await attempt().catch(the_error)
  if (!refreshable(first?.status)) return first
  const refreshed = await refresh()
  if (refreshed?.ok !== true) return first
  return attempt().catch(the_error)
}
