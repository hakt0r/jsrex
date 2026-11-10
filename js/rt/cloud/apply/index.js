import { find_record, validate_graph } from '../schema.js'
import { AUTH_APP, STEPS } from '../schema/constants.js'
import { plan_certs } from '../derive/index.js'
import { plan_cloud } from '../plan.js'
import { apply_certs } from './certs.js'
import { apply_dns } from './dns.js'
import { apply_gate } from './gate.js'

const the_error = (error) => error
const as_empty = () => ''

export const create_apply = (deps) => async (options = {}) => {
  const records = await deps.store.list()
  const valid = validate_graph(records)
  if (!valid.ok) return { ok: false, code: 'validation', errors: valid.errors }
  const only = select_only(options.only)
  const plan = plan_cloud(records, { node: options.node })
  if (plan.errors.length > 0) return { ok: false, code: 'validation', errors: plan.errors }
  const report = {
    ok: true,
    dryRun: options.dryRun === true,
    revision: await deps.store.revision(),
    node: plan.node,
    only,
  }
  return run_steps(only, { ...deps, plan, records, options, report })
}

const run_steps = async (only, ctx) => {
  for (const step of only) {
    const result = await run_step(step, ctx)
    ctx.report[step] = result
    if (result.ok === false) return { ...ctx.report, ok: false, error: { step, ...result } }
  }
  return ctx.report
}

const run_step = (step, ctx) => {
  if (step === 'dns') return run_dns(ctx)
  if (step === 'certs') return run_certs(ctx)
  if (step === 'gate') return run_gate(ctx)
  return run_gateway(ctx)
}

const run_dns = ({ plan, records, control, io, paths, options }) =>
  apply_dns({ plan, records, control, io, paths, dry: options.dryRun === true, force: options.force === true })

const run_certs = ({ records, io, paths, options }) =>
  apply_certs({ records, plan_certs, io, paths, dry: options.dryRun === true })

const run_gate = ({ plan, records, dispatch, paths, options }) =>
  apply_gate({
    plan,
    dispatch,
    authHost: auth_host(records, plan, paths),
    authorization: options.authorization,
    dry: options.dryRun === true,
  })

const run_gateway = async ({ plan, io, paths, options }) => {
  if (!plan.gateway) return { ok: true, changed: false, gateway: null }
  const text = JSON.stringify(plan.gateway, null, 2) + '\n'
  const current = await io.read(paths.gateway).catch(as_empty)
  const changed = current !== text
  if (options.dryRun === true || !changed) return { ok: true, changed, gateway: plan.gateway }
  const written = await write_state(io, paths, text)
  if (written instanceof Error) return { ok: false, code: 'gateway', message: written.message }
  return { ok: true, changed, written: true, gateway: plan.gateway }
}

const write_state = async (io, paths, text) => {
  const made = await io.mkdir(paths.backupDir).catch(the_error)
  if (made instanceof Error) return made
  return io.write(paths.gateway, text).catch(the_error)
}

const auth_host = (records, plan, paths) => {
  const route = plan.routes.find((entry) => entry.app === AUTH_APP)
  if (route) return route.host
  const app = find_record(records, 'app', AUTH_APP)
  return app?.spec?.hosts?.['@pr']?.[0] ?? app?.spec?.hosts?.['@st']?.[0] ?? paths.authHost
}

const select_only = (only) => {
  if (!Array.isArray(only) || only.length === 0) return STEPS
  return STEPS.filter((step) => only.includes(step))
}
