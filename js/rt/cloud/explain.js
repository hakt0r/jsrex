import { find_record } from './schema.js'
import { apps_of, hosts_map } from './schema/accessors.js'
import { plan_cloud } from './plan.js'

const WILDCARD = '*.'

export const explain = (records, host, options = {}) => {
  const plan = plan_cloud(records, options)
  const route = plan.routes.find((entry) => entry.host === host) ?? null
  return {
    host,
    node: plan.node,
    route: route ?? { host, app: null, scope: null },
    app: route === null ? null : find_record(records, 'app', route.app),
    dns: dns_of(plan, host),
    certs: certs_of(plan, host),
    gate: route === null ? null : gate_of(plan, host),
  }
}

export const explain_bucket = (records, name, options = {}) => {
  const plan = plan_cloud(records, options)
  const row = plan.buckets.find((entry) => entry.bucket === name) ?? null
  if (row === null) return missing_bucket(name)
  const app = declaring_app(records, row.host)
  const hosts = serving_hosts(row)
  return {
    bucket: name,
    row,
    app: app === null ? null : app_view(app, row),
    dns: dns_of_hosts(plan, hosts),
    certs: certs_of_hosts(plan, hosts),
    gate: gate_of_bucket(plan, row, hosts),
  }
}

const missing_bucket = (name) => ({
  bucket: name,
  row: null,
  app: null,
  dns: { lines: [], text: '' },
  certs: [],
  gate: null,
})

const declaring_app = (records, host) => apps_of(records).find((app) => app_hosts(app).includes(host)) ?? null

const app_hosts = (app) => Object.values(hosts_map(app)).flatMap((hosts) => (Array.isArray(hosts) ? hosts : []))

const app_view = (app, row) => ({ name: app.name, host: row.host, hosts: app_hosts(app) })

const serving_hosts = (row) =>
  Array.isArray(row.hosts) && row.hosts.length > 0 ? row.hosts : [row.host, row.source].filter(Boolean)

const dns_of_hosts = (plan, hosts) => {
  const lines = unique_lines(hosts.flatMap((host) => dns_of(plan, host).lines))
  return { lines, text: lines.map((line) => line.line).join('\n') }
}

const unique_lines = (lines) => [...new Map(lines.map((line) => [line.line, line])).values()]

const certs_of_hosts = (plan, hosts) => {
  if (!Array.isArray(plan.certs)) return []
  return unique_certs(hosts.flatMap((host) => certs_of(plan, host)))
}

const unique_certs = (certs) => [...new Map(certs.map((cert) => [cert.name, cert])).values()]

const gate_of_bucket = (plan, row, hosts) => ({
  hosts: plan.gate.access.filter((entry) => hosts.includes(entry.host)),
  bucket: { public: row.public, require: row.require },
})

const dns_of = (plan, host) => {
  const lines = plan.dns.lines.filter((line) => owns(line.owner, host))
  return { lines, text: lines.map((line) => line.line).join('\n') }
}

const owns = (owner, host) => owner === host || (owner.startsWith(WILDCARD) && host.endsWith(owner.slice(1)))

const certs_of = (plan, host) => {
  if (!Array.isArray(plan.certs)) return []
  return plan.certs.filter((cert) => cert.domains.some((domain) => covers(domain, host)))
}

const covers = (domain, host) => (domain.startsWith(WILDCARD) ? host.endsWith(domain.slice(1)) : domain === host)

const gate_of = (plan, host) => plan.gate.access.find((entry) => entry.host === host) ?? null

export const impact = (records, ref, options = {}) => {
  const [kind, name] = String(ref).split('/')
  const rest = records.filter((record) => !(record.kind === kind && record.name === name))
  return diff(plan_cloud(records, options), plan_cloud(rest, options))
}

const diff = (before, after) => ({
  routes: {
    add: after.routes.filter((route) => !has_route(before.routes, route)),
    remove: before.routes.filter((route) => !has_route(after.routes, route)),
  },
  dns: {
    add: after.dns.lines.filter((line) => !has_line(before.dns.lines, line)),
    remove: before.dns.lines.filter((line) => !has_line(after.dns.lines, line)),
  },
  certs: {
    add: cert_names(after).filter((name) => !cert_names(before).includes(name)),
    remove: cert_names(before).filter((name) => !cert_names(after).includes(name)),
  },
  gate: {
    add: after.gate.access.filter((row) => !has_host(before.gate.access, row.host)),
    remove: before.gate.access.filter((row) => !has_host(after.gate.access, row.host)),
  },
})

const has_route = (routes, route) => routes.some((entry) => entry.host === route.host && entry.app === route.app)
const has_line = (lines, line) => lines.some((entry) => entry.line === line.line)
const has_host = (rows, host) => rows.some((row) => row.host === host)
const cert_names = (plan) => (Array.isArray(plan.certs) ? plan.certs.map((cert) => cert.name) : [])
