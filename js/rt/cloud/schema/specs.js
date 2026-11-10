import { SCOPES, SPEC_FIELDS } from './constants.js'
import { check_records } from './records.js'
import {
  check_list,
  check_obj,
  check_optional,
  expect,
  is_absolute_path,
  is_bool,
  is_capability,
  is_capability_list,
  is_account_ref,
  is_bucket_name,
  is_bucket_root,
  is_cert_ref,
  is_challenge,
  is_dns_mode,
  is_fqdn,
  is_host_pattern,
  is_http_url,
  is_icon,
  is_int,
  is_ipv4,
  is_ipv6,
  is_object,
  is_port,
  is_reserved,
  is_serial,
  is_string,
  is_surface,
  is_tag,
  is_text,
  issue,
  unknown_fields,
} from './predicates.js'

export const check_spec = (record) => {
  if (record.kind === 'node') return check_node(record)
  if (record.kind === 'app') return check_app(record)
  if (record.kind === 'zone') return check_zone(record)
  if (record.kind === 'cert') return check_cert(record)
  if (record.kind === 'gateway') return check_gateway(record)
  if (record.kind === 'bucket') return check_bucket(record)
  return []
}

const check_node = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.node),
    ...check_list(record, 'spec.tags', spec.tags ?? [], is_tag, 'not a tag'),
    ...check_addrs(record, spec.addrs, 'spec.addrs'),
    ...check_addrs(record, spec.mesh, 'spec.mesh'),
    ...check_optional(record, 'spec.dynamic', spec.dynamic, is_bool, 'dynamic must be a boolean'),
    ...check_runtime(record, spec.runtime),
    ...(Array.isArray(spec.tags) && spec.tags.includes('@web') && (!is_ipv4(spec.addrs?.v4) || !is_ipv6(spec.addrs?.v6)) ? [issue(record, 'spec.addrs', 'a @web node needs v4 and v6')] : []),
    ...(Array.isArray(spec.tags) && spec.tags.includes('@dns') && !is_fqdn(spec.rdns) ? [issue(record, 'spec.rdns', 'a @dns node needs rdns')] : []),
  ]
}

const check_addrs = (record, addrs, path) => {
  if (addrs === undefined) return []
  if (!is_object(addrs)) return [issue(record, path, 'must be an object')]
  return [
    ...unknown_fields(record, path, addrs, ['v4', 'v6']),
    ...check_optional(record, `${path}.v4`, addrs.v4, is_ipv4, 'not an IPv4 literal'),
    ...check_optional(record, `${path}.v6`, addrs.v6, is_ipv6, 'not an IPv6 literal'),
  ]
}

const is_runtime_scope = (value) => value === 'system' || value === 'user'
const is_runtime_caps = (value) => value === 'unit' || value === 'file' || value === 'bless'
const is_runtime_arch = (value) => value === 'x86_64' || value === 'aarch64'

const RUNTIME_FIELDS = {
  bin: [is_absolute_path, 'bin must be an absolute path', true],
  unit: [is_text, 'unit must be a non-empty string', true],
  owner: [is_text, 'owner must be a non-empty string', true],
  scope: [is_runtime_scope, 'scope must be system or user', true],
  caps: [is_runtime_caps, 'caps must be unit, file or bless', true],
  arch: [is_runtime_arch, 'arch must be x86_64 or aarch64', true],
}

const check_runtime = (record, runtime) =>
  runtime === undefined ? [] : check_obj(record, 'spec.runtime', runtime, RUNTIME_FIELDS)

const check_app = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.app),
    ...check_list(record, 'spec.tags', spec.tags ?? [], is_tag, 'not a tag'),
    ...check_hosts(record, spec.hosts),
    ...check_optional(record, 'spec.entry', spec.entry, is_text, 'entry must be a string'),
    ...check_optional(record, 'spec.zone', spec.zone, is_fqdn, 'not an fqdn'),
    ...check_optional(record, 'spec.cert', spec.cert, is_cert_ref, 'cert must be auto, none or a cert name'),
    ...check_optional(record, 'spec.dns', spec.dns, is_dns_mode, 'dns must be address or alias'),
    ...check_optional(record, 'spec.enabled', spec.enabled, is_bool, 'enabled must be a boolean'),
    ...check_optional(record, 'spec.label', spec.label, is_text, 'label must be a string'),
    ...check_optional(record, 'spec.icon', spec.icon, is_icon, 'icon must be a data image, https URL or absolute path'),
    ...check_optional(record, 'spec.admin', spec.admin, is_bool, 'admin must be a boolean'),
    ...check_optional(record, 'spec.surface', spec.surface, is_surface, 'surface must be public, session or mixed'),
    ...check_optional(record, 'spec.account', spec.account, is_account_ref, 'account must be an absolute path or URL'),
    ...check_access(record, spec.access),
    ...alias_primary(record, spec),
  ]
}

const alias_primary = (record, spec) => {
  if (spec.dns !== 'alias' || host_count(spec.hosts) > 0) return []
  return [issue(record, 'spec.hosts', 'a dns alias app needs a primary host')]
}

const host_count = (hosts) => Object.values(is_object(hosts) ? hosts : {}).filter(Array.isArray).reduce((total, list) => total + list.length, 0)

const check_hosts = (record, hosts) => {
  if (hosts !== undefined && !is_object(hosts)) return [issue(record, 'spec.hosts', 'hosts must be an object')]
  const value = hosts ?? {}
  return [
    ...Object.keys(value).filter((scope) => !SCOPES.includes(scope)).map((scope) => issue(record, `spec.hosts.${scope}`, 'unknown scope')),
    ...host_entries(record, value),
    ...host_duplicates(record, value),
  ]
}

const host_entries = (record, hosts) =>
  Object.entries(hosts).flatMap(([scope, list]) => {
    if (!Array.isArray(list)) return [issue(record, `spec.hosts.${scope}`, 'hosts must be an array')]
    return list.flatMap((host, i) => expect(record, `spec.hosts.${scope}[${i}]`, host, is_fqdn, 'not an fqdn'))
  })

const host_duplicates = (record, hosts) => {
  const seen = new Set()
  return Object.entries(hosts).flatMap(([scope, list]) => {
    if (!Array.isArray(list)) return []
    return list.flatMap((host, i) => {
      if (seen.has(host)) return [issue(record, `spec.hosts.${scope}[${i}]`, `duplicate host ${host}`)]
      seen.add(host)
      return []
    })
  })
}

const check_access = (record, access) => {
  if (access === undefined) return []
  if (!is_object(access)) return [issue(record, 'spec.access', 'access must be an object')]
  const grants = access.grants ?? []
  return [
    ...check_obj(record, 'spec.access', access, { public: [is_bool, 'public must be a boolean', true], grants: [Array.isArray, 'grants must be an array', true], require: [is_object, 'require must be an object', true] }),
    ...check_grants(record, grants),
    ...check_require(record, access.require),
  ]
}

const check_grants = (record, grants) => {
  if (!Array.isArray(grants)) return []
  const seen = new Set()
  return grants.flatMap((grant, i) => {
    const path = `spec.access.grants[${i}]`
    const tag = is_object(grant) ? grant.tag : undefined
    const duplicate = is_text(tag) && seen.has(tag) ? [issue(record, `${path}.tag`, `duplicate grant ${tag}`)] : []
    if (is_text(tag)) seen.add(tag)
    return [...check_grant(record, grant, path), ...duplicate]
  })
}

const check_grant = (record, grant, path) => {
  if (!is_object(grant)) return [issue(record, path, 'grant must be an object')]
  const fields = { tag: [is_capability, 'not a capability tag'], label: [is_text, 'label must be a string', true], description: [is_string, 'description must be a string', true] }
  return [...reserved_grant(record, grant.tag, path), ...check_obj(record, path, grant, fields)]
}

const reserved_grant = (record, tag, path) =>
  is_reserved(tag) ? [issue(record, `${path}.tag`, `${tag} is reserved and cannot be a grant`)] : []

const check_require = (record, require) =>
  require === undefined ? [] : check_obj(record, 'spec.access.require', require, {
    any: [is_capability_list, 'not a capability tag', true],
    all: [is_capability_list, 'not a capability tag', true],
  })

const check_zone = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.zone),
    ...check_optional(record, 'spec.managed', spec.managed, (value) => value === 'cloud' || value === 'legacy', 'managed must be cloud or legacy'),
    ...check_optional(record, 'spec.headTtl', spec.headTtl, is_int, 'headTtl must be a non-negative integer'),
    ...check_soa(record, spec.soa),
    ...check_list(record, 'spec.ns', spec.ns ?? [], is_fqdn, 'not an fqdn'),
    ...check_mail(record, spec.mail),
    ...check_optional(record, 'spec.wildcard', spec.wildcard, is_tag, 'not a tag'),
    ...check_acme(record, spec.acme),
    ...check_defaults(record, spec.defaults),
    ...check_records(record, spec.records),
  ]
}

const check_soa = (record, soa) =>
  soa === undefined ? [] : check_obj(record, 'spec.soa', soa, {
    mname: [is_fqdn, 'not an fqdn'],
    rname: [is_fqdn, 'not an fqdn'],
    serial: [is_serial, 'serial must be a non-negative integer or "auto"'],
    refresh: [is_int, 'refresh must be a non-negative integer'],
    retry: [is_int, 'retry must be a non-negative integer'],
    expire: [is_int, 'expire must be a non-negative integer'],
    minimum: [is_int, 'minimum must be a non-negative integer'],
  })

const check_mail = (record, mail) =>
  mail === undefined ? [] : check_obj(record, 'spec.mail', mail, {
    exchange: [is_fqdn, 'not an fqdn'],
    preference: [is_int, 'preference must be a non-negative integer'],
    ttl: [is_int, 'ttl must be a non-negative integer', true],
  })

const check_acme = (record, acme) =>
  acme === undefined ? [] : check_obj(record, 'spec.acme', acme, {
    primary: [is_fqdn, 'not an fqdn'],
    ttl: [is_int, 'ttl must be a non-negative integer', true],
  })

const check_defaults = (record, defaults) =>
  defaults === undefined ? [] : check_obj(record, 'spec.defaults', defaults, {
    record: [is_int, 'ttl must be a non-negative integer', true],
    txt: [is_int, 'ttl must be a non-negative integer', true],
    ns: [is_int, 'ttl must be a non-negative integer', true],
    wildcard: [is_int, 'ttl must be a non-negative integer', true],
    acme: [is_int, 'ttl must be a non-negative integer', true],
  })

const check_cert = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.cert),
    ...expect(record, 'spec.challenge', spec.challenge, is_challenge, 'challenge must be dns or http'),
    ...check_list(record, 'spec.auto', spec.auto ?? [], is_fqdn, 'not an fqdn'),
    ...check_list(record, 'spec.domains', spec.domains ?? [], is_fqdn, 'not an fqdn'),
  ]
}

const check_gateway = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.gateway),
    ...check_optional(record, 'spec.fallback', spec.fallback, is_fqdn, 'not an fqdn'),
    ...check_proxies(record, spec.proxies),
    ...check_gateway_acme(record, spec.acme),
  ]
}

const check_proxies = (record, proxies) => {
  if (proxies === undefined) return []
  if (!Array.isArray(proxies)) return [issue(record, 'spec.proxies', 'proxies must be an array')]
  return proxies.flatMap((proxy, i) => check_proxy(record, proxy, `spec.proxies[${i}]`))
}

const check_proxy = (record, proxy, path) =>
  is_object(proxy)
    ? check_obj(record, path, proxy, { host: [is_host_pattern, 'not a host pattern'], target: [is_http_url, 'not an absolute http(s) URL'] })
    : [issue(record, path, 'proxy must be an object')]

const check_gateway_acme = (record, acme) =>
  acme === undefined ? [] : check_obj(record, 'spec.acme', acme, {
    http: [is_port, 'http must be an integer 1..65535'],
    webroot: [is_absolute_path, 'webroot must be an absolute path'],
  })

const check_bucket = (record) => {
  const spec = record.spec
  return [
    ...unknown_fields(record, 'spec', spec, SPEC_FIELDS.bucket),
    ...expect(record, 'name', record.name, is_bucket_name, 'bucket name must be 3-63 lowercase dns characters'),
    ...expect(record, 'spec.host', spec.host, is_fqdn, 'not an fqdn'),
    ...check_optional(record, 'spec.source', spec.source, is_fqdn, 'not an fqdn'),
    ...check_optional(record, 'spec.root', spec.root, is_bucket_root, 'root must be an absolute POSIX path without .. segments'),
    ...check_bucket_hosts(record, spec),
    ...check_optional(record, 'spec.enabled', spec.enabled, is_bool, 'enabled must be a boolean'),
    ...check_optional(record, 'spec.immutable', spec.immutable, is_bool, 'immutable must be a boolean'),
    ...check_optional(record, 'spec.list', spec.list, is_bool, 'list must be a boolean'),
    ...check_optional(record, 'spec.maxBytes', spec.maxBytes, is_int, 'maxBytes must be a non-negative integer'),
    ...check_optional(record, 'spec.maxObjects', spec.maxObjects, is_int, 'maxObjects must be a non-negative integer'),
    ...check_optional(record, 'spec.ttl', spec.ttl, is_int, 'ttl must be a non-negative integer'),
    ...check_cache(record, spec.cache),
    ...check_access(record, spec.access),
    ...(is_text(spec.source) && spec.source === spec.host ? [issue(record, 'spec.source', 'source must differ from host')] : []),
  ]
}

const check_bucket_hosts = (record, spec) => {
  if (spec.hosts === undefined) return []
  if (!Array.isArray(spec.hosts)) return [issue(record, 'spec.hosts', 'hosts must be an array')]
  const errors = spec.hosts.flatMap((host, i) => expect(record, `spec.hosts[${i}]`, host, is_fqdn, 'not an fqdn'))
  if (!spec.hosts.includes(spec.host)) errors.push(issue(record, 'spec.hosts', 'hosts must include spec.host'))
  if (is_text(spec.source) && !spec.hosts.includes(spec.source)) errors.push(issue(record, 'spec.hosts', 'hosts must include spec.source'))
  if (new Set(spec.hosts).size !== spec.hosts.length) errors.push(issue(record, 'spec.hosts', 'hosts must be unique'))
  return errors
}

const check_cache = (record, cache) =>
  cache === undefined
    ? []
    : check_obj(record, 'spec.cache', cache, {
      maxBytes: [is_int, 'maxBytes must be a non-negative integer', true],
      maxObjects: [is_int, 'maxObjects must be a non-negative integer', true],
      ttl: [is_int, 'ttl must be a non-negative integer', true],
    })
