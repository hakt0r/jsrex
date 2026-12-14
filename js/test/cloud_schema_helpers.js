// Shared fixtures for the cloud schema smoke tests.
import { find_record } from '../rt/cloud/schema.js'

export const stamp = { at: '2026-10-22T16:00:00Z', by: 'anx' }
export const record = (kind, name, spec) => ({ kind, name, revision: 1, pinned: false, updated: stamp, spec })

export const node_record = () =>
  record('node', 'node1', {
    tags: ['@web', '@dns', '@pr'],
    addrs: { v4: '203.0.113.10', v6: '2001:db8::1' },
    mesh: { v4: '100.64.0.1', v6: 'fd7a:115c:a1e0::1' },
    dynamic: false,
    rdns: 'ns1.infra.example',
    url: 'https://hazel.example',
  })

export const app_record = () =>
  record('app', 'union', {
    tags: ['@book'],
    hosts: { '@pr': ['union.hazel.example'], '@dv': ['union.dv.hazel.example'] },
    entry: 'index.js',
    zone: 'hazel.example',
    cert: 'auto',
    dns: 'address',
    enabled: true,
    access: {
      public: false,
      grants: [{ tag: '@union:reader', label: 'Union reader', description: 'Read Union for our Kids' }],
      require: { any: ['@union:reader'], all: [] },
    },
  })

export const zone_record = () =>
  record('zone', 'hazel.example', {
    managed: 'cloud',
    headTtl: 300,
    soa: { mname: 'ns1.infra.example', rname: 'hostmaster.hazel.example', serial: 6, refresh: 3600, retry: 600, expire: 86400, minimum: 60 },
    ns: ['ns1.infra.example', 'ns2.infra.example'],
    mail: { exchange: 'mail.hazel.example', preference: 10, ttl: 43200 },
    wildcard: '@web',
    acme: { primary: 'hazel.example', ttl: 300 },
    defaults: { record: 43200, txt: 600, ns: 43200, wildcard: 43200, acme: 300 },
    records: [{ owner: 'hazel.example', type: 'TXT', value: 'v=spf1 mx -all', ttl: 600 }],
  })

export const cert_record = () => record('cert', 'cloud-wildcard', { challenge: 'dns', auto: ['hazel.example'], domains: [] })

export const gateway_record = () =>
  record('gateway', 'main', {
    fallback: 'hazel.example',
    proxies: [{ host: 'mail.hazel.example', target: 'http://127.0.0.1:9080' }],
    acme: { http: 80, webroot: '/var/www/jsrex/acme' },
  })

export const base_graph = () => [node_record(), app_record(), zone_record(), cert_record(), gateway_record()]

export const app_spec = (records) => find_record(records, 'app', 'union').spec
export const zone_spec = (records) => find_record(records, 'zone', 'hazel.example').spec

export const with_app_spec = (records, spec) => records.map((entry) => (entry.kind === 'app' ? { ...entry, spec } : entry))
export const with_zone_spec = (records, spec) => records.map((entry) => (entry.kind === 'zone' ? { ...entry, spec } : entry))
export const with_cert_spec = (records, spec) => records.map((entry) => (entry.kind === 'cert' ? { ...entry, spec } : entry))
