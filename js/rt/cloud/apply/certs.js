const the_error = (error) => error
const as_empty = () => ''

export const apply_certs = async ({ records, plan_certs, io, paths, dry }) => {
  const plan = plan_certs(records)
  if (plan instanceof Error) return { ok: false, code: 'validation', message: plan.message }
  const current = await read_plan(io, paths.certPlan)
  const changed = !same_plan(current, plan)
  const report = { certs: plan, changed }
  if (dry || !changed) return { ok: true, ...report }
  const written = await write_all(io, paths, plan)
  if (written instanceof Error) return { ok: false, code: 'certs', message: written.message }
  return { ok: true, ...report, written: true }
}

const read_plan = async (io, path) => {
  const text = await io.read(path).catch(as_empty)
  if (text === '') return []
  const parsed = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  return Array.isArray(parsed) ? parsed : []
}

const same_plan = (current, plan) => current.length === plan.length && plan.every((cert) => find_same(current, cert))

const find_same = (current, cert) => {
  const row = current.find((entry) => entry?.name === cert.name)
  if (row === undefined) return false
  return row.challenge === cert.challenge && same_domains(row.domains, cert.domains)
}

const same_domains = (left, right) => {
  if (!Array.isArray(left) || left.length !== right.length) return false
  const sorted = [...right].sort()
  return [...left].sort().every((domain, index) => domain === sorted[index])
}

const parent_of = (path) => {
  const at = path.lastIndexOf('/')
  return at < 0 ? '.' : path.slice(0, at)
}

const write_all = async (io, paths, plan) => {
  const made = await io.mkdir(paths.certDir ?? parent_of(paths.certPlan)).catch(the_error)
  if (made instanceof Error) return made
  const plan_write = await io.write(paths.certPlan, JSON.stringify(plan, null, 2) + '\n').catch(the_error)
  if (plan_write instanceof Error) return plan_write
  return io.write(paths.certRequest, String(Date.now()) + '\n').catch(the_error)
}
