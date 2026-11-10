const DEFAULT_BIN = '/var/www/jsrex/bin/jsrex'
const DEFAULT_UNIT = 'jsrex.service'
const DEFAULT_OWNER = 'www-data:www-data'
const DEFAULT_DEPLOY_ROOT = '/_deploy'
const SYSTEM_PREFIX = '/var/www'
const CLOUD_ROOT = '/_cloud'

const truthy = (value) => value === true || value === 'true'

export const parse_targets = (value) => {
  if (Array.isArray(value)) return value.map(string_of).filter(Boolean)
  return string_of(value).split(',').map(string_of).filter(Boolean)
}

export const select_nodes = (records, selection = {}) => {
  const nodes = (Array.isArray(records) ? records : []).filter(is_node)
  const selected = new Map()
  if (truthy(selection.all)) nodes.forEach((record) => selected.set(record.name, record))
  if (selection.tag != null) pick_tag(nodes, selection.tag, selected)
  for (const name of parse_targets(selection.node)) pick_name(nodes, name, selected)
  if (selected.size === 0) throw new Error('deploy engine: no nodes matched the selection')
  return [...selected.values()]
}

export const plan_target = (graph_record, local_record, arch = null) => {
  const name = graph_record?.name
  const local = local_record
  if (!is_object(local)) return failure(name, 'node ' + name + ' has no local record')
  const ssh = string_of(local.ssh)
  if (ssh === '') return failure(name, 'node ' + name + ' has no ssh transport')
  const spec = is_object(graph_record?.spec) ? graph_record.spec : {}
  const graph_runtime = is_object(spec.runtime) ? spec.runtime : {}
  const local_runtime = is_object(local.runtime) ? local.runtime : {}
  const runtime = { ...graph_runtime, ...local_runtime }
  const bin = string_of(runtime.bin) || string_of(local.remote_jsrex) || DEFAULT_BIN
  const scope = string_of(runtime.scope) || (bin.startsWith(SYSTEM_PREFIX) ? 'system' : 'user')
  const owner = string_of(runtime.owner) || (scope === 'system' ? DEFAULT_OWNER : null)
  const caps = string_of(runtime.caps) || (scope === 'system' ? 'unit' : 'file')
  const unit = string_of(runtime.unit) || DEFAULT_UNIT
  const resolved_arch = string_of(runtime.arch) || string_of(arch) || null
  return {
    ok: true,
    target: {
      name,
      url: spec.url ?? local.url ?? null,
      ssh,
      signing_key: local.signing_key ?? null,
      remote_jsrex: local.remote_jsrex ?? null,
      deploy_root: string_of(local.deploy_root) || DEFAULT_DEPLOY_ROOT,
      tags: tags_of(spec, local),
      arch: resolved_arch,
      runtime: { bin, scope, owner, caps, unit, arch: resolved_arch },
    },
  }
}

export const group_by_arch = (targets) => {
  const groups = {}
  for (const target of Array.isArray(targets) ? targets : []) {
    const arch = target?.arch
    if (!arch) continue
    groups[arch] = groups[arch] ?? []
    groups[arch].push(target)
  }
  return groups
}

export const cloud_root = (value) => {
  const root = string_of(value) || CLOUD_ROOT
  return (root.startsWith('/') ? root : '/' + root).replace(/\/+$/, '')
}

const string_of = (value) => (typeof value === 'string' ? value.trim() : '')

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const is_node = (record) => record?.kind === 'node' && typeof record.name === 'string'

const tags_of = (spec, local) => {
  if (Array.isArray(spec.tags)) return spec.tags
  return Array.isArray(local.tags) ? local.tags : []
}

const pick_tag = (nodes, tag, selected) => {
  for (const record of nodes) {
    if (Array.isArray(record.spec?.tags) && record.spec.tags.includes(tag)) selected.set(record.name, record)
  }
}

const pick_name = (nodes, name, selected) => {
  for (const record of nodes) {
    if (record.name === name) selected.set(record.name, record)
  }
}

const failure = (name, error) => ({ ok: false, name, error })
