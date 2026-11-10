const EXPIRY_MARGIN = 60_000
const KINDS = ['deploy', 'cloud']
const URL_PATTERN = /^https:\/\/[^/\s]+(\/[^\s]*)?$/

const failure = (message) => ({ ok: false, message })

export const name_of = (value) => (typeof value === 'string' && value.trim() !== '' ? value.trim() : null)

export const normalize_url = (value) => {
  const text = String(value ?? '').trim().replace(/\/+$/, '')
  return URL_PATTERN.test(text) ? text : null
}

export const project_record = (name) => ({ version: 1, node: name })

export const canonical_name = (loaded, name) => {
  const nodes = loaded.nodes?.nodes ?? {}
  if (nodes[name]) return name
  const found = Object.entries(nodes).find(([, node]) => Array.isArray(node?.aliases) && node.aliases.includes(name))
  return found ? found[0] : null
}

export const add_node = (loaded, options) => {
  const name = name_of(options.name)
  if (name === null) return failure('node name is required')
  const url = normalize_url(options.url)
  if (url === null) return failure('--url must be an https:// URL without a trailing slash')
  const nodes = loaded.nodes ?? {}
  const existing = nodes.nodes?.[name] ?? null
  if (existing && !options.force) return failure(`node ${name} already exists (use --force)`)
  const record = node_record(options, url, existing)
  const next = { ...nodes, nodes: { ...nodes.nodes, [name]: record } }
  if (options.default) next.default = name
  return { ok: true, name, nodes: next }
}

export const rename_secrets = (group, old, next) =>
  Object.fromEntries(
    Object.entries(group).map(([kind, record]) => [
      kind,
      record?.secret ? { ...record, secret: `node:${next}:${kind}` } : record,
    ]),
  )

export const rename_node = (loaded, old, next) => {
  const key = canonical_name(loaded, old)
  const name = name_of(next)
  if (key === null) return failure(`unknown node ${old ?? ''}`)
  if (name === null) return failure('new node name is required')
  const nodes = loaded.nodes ?? {}
  if (nodes.nodes?.[name]) return failure(`node ${name} already exists`)
  const { [key]: record, ...rest } = nodes.nodes
  const next_nodes = { ...nodes, nodes: { ...rest, [name]: record } }
  if (nodes.default === key) next_nodes.default = name
  return {
    ok: true,
    name,
    old: key,
    nodes: next_nodes,
    tokens: rename_tokens(loaded.tokens, key, name, (group) => rename_secrets(group, key, name)),
    moved: secret_indices(loaded.tokens?.tokens?.[key], key, name),
  }
}

export const remove_node = (loaded, name, options = {}) => {
  const key = canonical_name(loaded, name)
  if (key === null) return failure(`unknown node ${name ?? ''}`)
  const nodes = loaded.nodes ?? {}
  const group = loaded.tokens?.tokens?.[key] ?? {}
  if (Object.keys(group).length > 0 && !options.purge && !options.force) {
    return failure(`node ${key} has tokens; rerun with --force or --purge`)
  }
  const files = options.purge ? token_files(group, key, options.tokenPath) : []
  const secrets = options.purge ? secret_keys(group) : []
  const { [key]: _node, ...rest } = nodes.nodes ?? {}
  const { [key]: _tokens, ...token_groups } = loaded.tokens?.tokens ?? {}
  return {
    ok: true,
    name: key,
    files,
    secrets,
    nodes: { ...nodes, nodes: rest, default: nodes.default === key ? null : nodes.default },
    tokens: { ...(loaded.tokens ?? {}), tokens: token_groups },
  }
}

export const token_expiry = (record, now = Date.now()) => {
  const exp = Number(record?.exp)
  if (!Number.isFinite(exp)) return { expiresIn: null, expired: false }
  const expiresIn = exp * 1000 - now
  return { expiresIn, expired: expiresIn <= EXPIRY_MARGIN }
}

export const node_row = (name, node, tokens, now = Date.now()) => {
  const group = tokens?.tokens?.[name] ?? {}
  const kinds = Object.fromEntries(KINDS.filter((kind) => group[kind]).map((kind) => [kind, token_expiry(group[kind], now)]))
  return {
    name,
    url: node?.url ?? null,
    addrs: node?.addrs ?? null,
    mesh: node?.mesh ?? null,
    dynamic: node?.dynamic === true,
    rdns: node?.rdns ?? null,
    aliases: Array.isArray(node?.aliases) ? node.aliases : [],
    ssh: typeof node?.ssh === 'string',
    signingKey: typeof node?.signing_key === 'string',
    tags: Array.isArray(node?.tags) ? node.tags : [],
    remoteJsrex: node?.remote_jsrex ?? null,
    deployRoot: node?.deploy_root ?? null,
    cloudRoot: node?.cloud_root ?? null,
    runtime: object_or_null(node?.runtime),
    hasDeploy: Boolean(group.deploy),
    hasCloud: Boolean(group.cloud),
    tokens: kinds,
    expiresIn: nearest_expiry(kinds),
  }
}

export const rows_of = (loaded, now = Date.now()) =>
  Object.entries(loaded.nodes?.nodes ?? {})
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([name, node]) => ({ ...node_row(name, node, loaded.tokens, now), default: name === loaded.nodes?.default }))

export const diff_nodes = (before, after) => {
  const old_nodes = before?.nodes ?? {}
  const new_nodes = after?.nodes ?? {}
  const names = [...new Set([...Object.keys(old_nodes), ...Object.keys(new_nodes)])].sort()
  return names
    .filter((name) => JSON.stringify(old_nodes[name]) !== JSON.stringify(new_nodes[name]))
    .map((name) => change_of(name, old_nodes[name], new_nodes[name]))
}

const node_record = (options, url, existing) => ({
  url,
  ...field('ssh', options.ssh),
  ...field('remote_jsrex', options.remoteJsrex),
  ...field('signing_key', options.signingKey),
  ...field('deploy_root', options.deployRoot),
  ...field('cloud_root', options.cloudRoot),
  ...field('rdns', options.rdns),
  ...address_field('addrs', options.v4, options.v6),
  ...address_field('mesh', options.meshV4, options.meshV6),
  ...dynamic_field(options.dynamic),
  ...aliases_field(options.aliases),
  ...tags_field(existing),
  ...runtime_field(existing),
})

const field = (key, value) => (typeof value === 'string' && value !== '' ? { [key]: value } : {})

const address_field = (key, v4, v6) => {
  const value = { ...field('v4', v4), ...field('v6', v6) }
  return Object.keys(value).length > 0 ? { [key]: value } : {}
}

const dynamic_field = (dynamic) => (dynamic === true ? { dynamic: true } : {})

const aliases_field = (aliases) => {
  const list = [...new Set((Array.isArray(aliases) ? aliases : []).map(name_of).filter(Boolean))]
  return list.length > 0 ? { aliases: list } : {}
}

const tags_field = (existing) => (Array.isArray(existing?.tags) ? { tags: existing.tags } : {})

const runtime_field = (existing) => {
  const runtime = object_or_null(existing?.runtime)
  return runtime ? { runtime } : {}
}

const object_or_null = (value) =>
  value !== null && typeof value === 'object' && !Array.isArray(value) ? value : null

const rename_tokens = (tokens, old, next, map = (group) => group) => {
  const groups = tokens?.tokens ?? {}
  if (!groups[old]) return tokens
  const { [old]: group, ...rest } = groups
  return { ...tokens, tokens: { ...rest, [next]: map(group) } }
}

const secret_indices = (group, old, next) =>
  Object.entries(group ?? {}).flatMap(([kind, record]) =>
    record?.secret ? [{ from: record.secret, to: `node:${next}:${kind}` }] : [],
  )

const token_files = (group, name, token_path) =>
  [
    ...new Set(
      Object.entries(group)
        .map(([kind, record]) => record?.file ?? (record?.secret ? null : token_path ? token_path(name, kind) : null))
        .filter(Boolean),
    ),
  ]

const secret_keys = (group) => Object.values(group).flatMap((record) => (record?.secret ? [record.secret] : []))

const nearest_expiry = (kinds) => {
  const values = Object.values(kinds)
    .map((kind) => kind.expiresIn)
    .filter((value) => value != null)
  return values.length === 0 ? null : Math.min(...values)
}

const change_of = (name, before, after) => {
  if (!before) return { name, kind: 'added', url: after.url ?? null, tags: after.tags ?? [] }
  if (!after) return { name, kind: 'removed', url: null, tags: [] }
  return { name, kind: 'changed', url: [before.url ?? null, after.url ?? null], tags: [before.tags ?? [], after.tags ?? []] }
}
