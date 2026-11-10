const PATH = '/api/cloud/gate'
const JSON_TYPE = 'application/json'
const the_error = (error) => error

export const apply_gate = async ({ plan, dispatch, authHost, authorization, dry }) => {
  if (typeof authHost !== 'string' || authHost === '') return no_host()
  const body = {
    catalog: plan.gate.catalog,
    access: plan.gate.access,
    apps: plan.gate.apps ?? [],
    buckets: plan.gate.buckets ?? [],
  }
  const current = await read_gate(dispatch, authHost, authorization)
  if (current instanceof Error) return gate_error(current.message)
  if (current.status === 401 || current.status === 403) return denied()
  const changed = !same(current.value, body)
  const report = {
    catalog: body.catalog.length,
    access: body.access.length,
    apps: body.apps.length,
    buckets: body.buckets.length,
    changed,
  }
  if (dry || !changed) return { ok: true, ...report }
  return write_gate(dispatch, authHost, authorization, body, report)
}

const no_host = () => ({ ok: false, code: 'gate', message: 'no auth app host in the graph' })
const gate_error = (message) => ({ ok: false, code: 'gate', message })
const denied = () => ({ ok: false, code: 'denied', message: 'auth refused the gate token' })

const read_gate = async (dispatch, host, authorization) => {
  const response = await dispatch(request_for(host, 'GET', authorization)).catch(the_error)
  if (response instanceof Error) return response
  if (response.status !== 200) return { status: response.status, value: null }
  return { status: 200, value: await response.json().catch(the_error) }
}

const write_gate = async (dispatch, host, authorization, body, report) => {
  const response = await dispatch(request_for(host, 'POST', authorization, JSON.stringify(body))).catch(the_error)
  if (response instanceof Error) return gate_error(response.message)
  if (!response.ok) return gate_error('auth rejected the write: ' + response.status)
  return { ok: true, ...report, written: true }
}

const request_for = (host, method, authorization, body) =>
  new Request(`https://${host}${PATH}`, {
    method,
    headers: { host, authorization, 'content-type': JSON_TYPE },
    body,
  })

const same = (current, next) =>
  JSON.stringify(current?.catalog ?? []) === JSON.stringify(next.catalog) &&
  JSON.stringify(current?.access ?? []) === JSON.stringify(next.access) &&
  JSON.stringify(current?.apps ?? []) === JSON.stringify(next.apps) &&
  JSON.stringify(current?.buckets ?? []) === JSON.stringify(next.buckets)
