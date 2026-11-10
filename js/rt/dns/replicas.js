import { readFile, appSection } from 'rt:std'

const CONFIG = await appSection('dns')

const DEFAULT_REPLICAS = '/etc/jsrex/replicas.json'
const TIMEOUT = 5000
const HEADERS = { 'content-type': 'text/plain; charset=utf-8' }
const the_error = (error) => error
const as_null = () => null

const is_replica = (value) =>
  value !== null && typeof value === 'object' && typeof value.url === 'string' && typeof value.token === 'string'

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

export async function loadReplicas(path = CONFIG.replicasFile ?? DEFAULT_REPLICAS) {
  const text = await readFile(path, { encoding: 'utf8' }).catch(the_error)
  if (text instanceof Error) return []
  const parsed = parse(text)
  return Array.isArray(parsed) ? parsed.filter(is_replica) : []
}

export const replicaStatus = (replica) => call(replica, 'GET', '/_dns/status')
export const replicaZone = (replica) => call(replica, 'GET', '/_dns/zone')

async function call(replica, method, path) {
  const request = {
    method,
    headers: { ...HEADERS, 'x-dns-sync': replica.token },
    signal: AbortSignal.timeout(TIMEOUT),
  }
  const response = await fetch(replica.url + path, request).catch(the_error)
  if (response instanceof Error) return { ok: false, url: replica.url, error: response.message }
  const value = await response.json().catch(as_null)
  if (value === null) return { ok: false, url: replica.url, status: response.status, error: 'invalid reply' }
  return { ...value, url: replica.url }
}
