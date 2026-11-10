import { apps_of, buckets_of, hosts_map, is_active, node_scopes } from './accessors.js'
import { SCOPE_ORDER } from './constants.js'
import { is_ipv4, is_ipv6, is_text } from './predicates.js'

export const derived_candidates = (zone, apps, node) => {
  const apex = zone?.name ?? ''
  const spec = zone?.spec ?? {}
  const types = address_types(node)
  const wildcard = spec.wildcard && node_has_tag(node, spec.wildcard) ? types : []
  const candidates = [
    ...ancillary_candidates(spec, apex),
    ...types.map((type) => ({ owner: apex, type })),
    ...wildcard.map((type) => ({ owner: `*.${apex}`, type })),
    ...host_candidates(apps, apex, types, node_scopes(node)),
  ]
  const unique = new Map(candidates.map((candidate) => [candidate_key(candidate), candidate]))
  return [...unique.values()].sort(by_candidate)
}

export function materialise(records, node) {
  const scopes = node_scopes(node)
  return apps_of(records).filter(is_active).flatMap((app) => app_routes(app, scopes)).sort(by_route)
}

export const catalog_of = (records) => [...apps_of(records), ...buckets_of(records)].flatMap(app_catalog).sort(by_catalog)

export const apps_catalog_of = (records) => apps_of(records).filter(is_active).map(app_entry).sort(by_app)

const primary_host = (app) => {
  const hosts = hosts_map(app)
  for (const scope of SCOPE_ORDER) {
    const list = hosts[scope]
    if (Array.isArray(list) && list.length > 0) return list[0]
  }
  return null
}

const app_entry = (app) => {
  const host = primary_host(app)
  const access = app?.spec?.access ?? {}
  return {
    name: app.name,
    label: is_text(app?.spec?.label) ? app.spec.label : app.name,
    icon: is_text(app?.spec?.icon) ? app.spec.icon : '',
    host,
    url: host === null ? null : `https://${host}`,
    tags: Array.isArray(app?.spec?.tags) ? app.spec.tags.filter(is_text) : [],
    admin: app?.spec?.admin === true,
    surface: app?.spec?.surface === 'session' || app?.spec?.surface === 'mixed' ? app.spec.surface : 'public',
    account: typeof app?.spec?.account === 'string' ? app.spec.account : '',
    public: access.public === true,
    require: {
      any: Array.isArray(access?.require?.any) ? [...access.require.any] : [],
      all: Array.isArray(access?.require?.all) ? [...access.require.all] : [],
    },
  }
}

const by_app = (left, right) => by_text(left.name, right.name)

const address_types = (node) => [
  ...(is_ipv4(node?.spec?.addrs?.v4) ? ['A'] : []),
  ...(is_ipv6(node?.spec?.addrs?.v6) ? ['AAAA'] : []),
]

const ancillary_candidates = (spec, apex) => [
  ...(Array.isArray(spec.ns) ? spec.ns.map(() => ({ owner: apex, type: 'NS' })) : []),
  ...(spec.mail ? [{ owner: apex, type: 'MX' }] : []),
  ...(spec.acme?.primary && spec.acme.primary !== apex ? [{ owner: `_acme-challenge.${apex}`, type: 'CNAME' }] : []),
]

const host_candidates = (apps, apex, types, scopes) =>
  (apps ?? []).filter((app) => is_active(app) && app_in_zone(app, apex)).flatMap((app) => app_host_candidates(app, types, scopes))

const app_in_zone = (app, apex) => {
  if (is_text(app?.spec?.zone)) return app.spec.zone === apex
  return Object.values(hosts_map(app)).filter(Array.isArray).flat().some((host) => host === apex || host.endsWith(`.${apex}`))
}

const app_host_candidates = (app, types, scopes) =>
  Object.entries(hosts_map(app))
    .filter(([scope, hosts]) => scopes.includes(scope) && Array.isArray(hosts))
    .flatMap(([, hosts]) => hosts.flatMap((host) => host_candidates_for(app, host, types)))

const host_candidates_for = (app, host, types) =>
  app.spec?.dns === 'alias' ? [{ owner: host, type: 'CNAME' }] : types.map((type) => ({ owner: host, type }))

const candidate_key = (entry) => `${normalise_owner(entry?.owner)}|${entry?.type}`
const normalise_owner = (owner) => (typeof owner === 'string' ? owner.toLowerCase().replace(/\.$/, '') : '')
const node_has_tag = (node, tag) => Array.isArray(node?.spec?.tags) && node.spec.tags.includes(tag)
const by_candidate = (left, right) => by_text(candidate_key(left), candidate_key(right))

const app_routes = (app, scopes) =>
  Object.entries(hosts_map(app)).flatMap(([scope, hosts]) => {
    if (!scopes.includes(scope) || !Array.isArray(hosts)) return []
    return hosts.map((host) => ({ host, app: app.name, scope }))
  })

const by_route = (left, right) => by_text(left.host, right.host) || by_text(left.scope, right.scope) || by_text(left.app, right.app)
const by_text = (left, right) => (left < right ? -1 : left > right ? 1 : 0)

const app_catalog = (app) =>
  (Array.isArray(app?.spec?.access?.grants) ? app.spec.access.grants.filter((grant) => grant && typeof grant === 'object') : []).map((grant) => ({
    tag: grant.tag,
    label: is_text(grant.label) ? grant.label : grant.tag,
    description: typeof grant.description === 'string' ? grant.description : '',
    app: app.name,
    active: is_active(app),
  }))

const by_catalog = (left, right) => by_text(left.tag, right.tag) || by_text(left.app, right.app)
