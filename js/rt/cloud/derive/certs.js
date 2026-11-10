import { CERT_SCOPES } from '../schema/constants.js'

const CHALLENGES = ['dns', 'http']

export const plan_certs = (records) => {
  const graph = Array.isArray(records) ? records : []
  const zones = graph.filter(is_zone)
  const managed = zones.filter(is_managed_zone)
  const apps = graph.filter(is_app)
  const planned = graph.filter(is_cert).map((cert) => plan_cert(cert, zones, managed, apps))
  const failure = planned.find(is_error)
  if (failure) return failure
  return planned.sort(by_name)
}

const plan_cert = (cert, zones, managed, apps) => {
  const spec = cert.spec ?? {}
  const challenge = spec.challenge
  if (!CHALLENGES.includes(challenge)) return new Error(`cert ${cert.name}: challenge must be dns or http`)
  const explicit = list_of(spec.domains)
  const uncovered = challenge === 'dns' ? explicit.find((domain) => !covered(domain, zones)) : undefined
  if (uncovered) return new Error(`cert ${cert.name}: ${uncovered} has no zone record`)
  const derived = auto_domains(list_of(spec.auto), managed, apps)
  return { name: cert.name, challenge, domains: sorted_unique([...explicit, ...derived]) }
}

const auto_domains = (auto, zones, apps) =>
  auto.flatMap((name) => {
    const zone = zones.find((candidate) => candidate.name === name)
    return zone ? zone_domains(zone, apps) : []
  })

const zone_domains = (zone, apps) => [zone.name, `*.${zone.name}`, ...app_domains(apps, zone.name)]

const app_domains = (apps, apex) =>
  apps
    .filter(is_enabled)
    .flatMap((app) => app_hosts(app).flatMap((host) => (within(host, apex) ? expand(host) : [])))

const app_hosts = (app) => CERT_SCOPES.flatMap((scope) => hosts_in(app, scope))

const hosts_in = (app, scope) => {
  const hosts = app.spec?.hosts?.[scope]
  return Array.isArray(hosts) ? hosts : []
}

const expand = (host) => (host.startsWith('*.') ? [host, host.slice(2)] : [host])

const covered = (domain, zones) => zones.some((zone) => within(base_domain(domain), zone.name))

const base_domain = (domain) => {
  const name = String(domain)
  return name.startsWith('*.') ? name.slice(2) : name
}

const within = (host, apex) => host === apex || host.endsWith(`.${apex}`)

const list_of = (value) => (Array.isArray(value) ? value : [])

const sorted_unique = (domains) => [...new Set(domains.map(lowercase))].sort()

const lowercase = (value) => String(value).toLowerCase()

const is_zone = (record) => record?.kind === 'zone'
const is_managed_zone = (record) => is_zone(record) && record.spec?.managed !== 'legacy'
const is_app = (record) => record?.kind === 'app'
const is_cert = (record) => record?.kind === 'cert'
const is_enabled = (app) => app.spec?.enabled !== false
const is_error = (value) => value instanceof Error

const by_name = (left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0)
