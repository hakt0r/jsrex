const MAIN = 'main'

export const plan_gateway = (records) => {
  const graph = Array.isArray(records) ? records : []
  const gateway = graph.find(is_main)
  if (!gateway) return null
  const spec = gateway.spec ?? {}
  return { fallback: spec.fallback, proxies: sorted_proxies(spec.proxies), acme: spec.acme }
}

const sorted_proxies = (proxies) => (Array.isArray(proxies) ? [...proxies].sort(by_host) : [])

const is_main = (record) => record?.kind === 'gateway' && record.name === MAIN

const by_host = (left, right) => (left.host < right.host ? -1 : left.host > right.host ? 1 : 0)
