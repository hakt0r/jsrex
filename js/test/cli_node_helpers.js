// Shared fixtures for the node CLI smoke tests.
export const b64 = (value) => btoa(JSON.stringify(value)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
export const jwt = (payload) => `${b64({ alg: 'EdDSA' })}.${b64(payload)}.sig`
export const future = Math.floor(Date.now() / 1000) + 3600

export const fake = (files = {}) => {
  const { env: environment = {}, ...rest } = files
  const data = new Map(Object.entries(rest))
  const modes = new Map()
  const dirs = new Set()
  const io = {
    env: (key) => ({ HOME: '/home/test', PWD: '/work/project', ...environment })[key],
    readFile: async (path) => (data.has(path) ? data.get(path) : Promise.reject(new Error('missing'))),
    writeFile: async (path, value) => { data.set(path, value) },
    stat: async (path) => (data.has(path) ? { mode: modes.get(path) ?? 0o600 } : Promise.reject(new Error('missing'))),
    mkdir: async (path) => { dirs.add(path) },
    chmod: async (path, mode) => { modes.set(path, mode) },
    remove: async (path) => { data.delete(path) },
  }
  return { io, data, modes, dirs }
}

export const memory = () => {
  const values = new Map()
  return {
    values,
    get: async (key) => values.get(key) ?? null,
    set: async (key, value) => { values.set(key, value) },
    remove: async (key) => values.delete(key),
  }
}

export const base = (io, extra = {}) => ({
  io,
  secrets: memory(),
  configDir: '/cfg/jsrex',
  stateDir: '/state/jsrex',
  cwd: '/work/project',
  ...extra,
})

export const nodes_file = (nodes, selected = null) => JSON.stringify({ version: 1, default: selected, nodes })
export const tokens_file = (tokens) => JSON.stringify({ version: 1, tokens })

export const capture = async (fn) => {
  const lines = []
  const original = console.log
  console.log = (...parts) => lines.push(parts.join(' '))
  try {
    await fn()
  } finally {
    console.log = original
  }
  return lines
}

export const response = (status, body = null) => ({
  ok: status >= 200 && status < 300,
  status,
  text: async () => (body === null ? '' : JSON.stringify(body)),
  json: async () => body,
  headers: { get: () => null },
})

export const fetch_of = (health, graph) => async (url) => (url.endsWith('/_health') ? health : graph)
