export const KINDS = ['node', 'app', 'zone', 'cert', 'gateway', 'bucket']
export const SCOPES = ['@pr', '@st', '@dv']
export const SCOPE_ORDER = SCOPES
export const CERT_SCOPES = SCOPES.slice(0, 2)
export const STEPS = ['dns', 'certs', 'gate', 'gateway']
export const AUTH_APP = 'auth'
export const CLOUD_PATH = '/_cloud'
export const DEPLOY_PATH = '/_deploy'
export const HEALTH_PATH = '/_health'
export const RESERVED = ['@admin', '@user', ...SCOPES]
export const RECORD_TYPES = ['A', 'AAAA', 'CNAME', 'MX', 'TXT', 'NS', 'SRV', 'PTR']
export const ENVELOPE_FIELDS = ['kind', 'name', 'revision', 'pinned', 'updated', 'spec', 'source']
export const DERIVED_FIELDS = ['origin', 'locked', 'source', 'derived']
export const RECORD_FIELDS = ['owner', 'type', 'value', 'ttl', 'ptr', 'shadow']
export const SPEC_FIELDS = {
  node: ['tags', 'addrs', 'rdns', 'url', 'mesh', 'dynamic', 'runtime'],
  app: ['tags', 'hosts', 'entry', 'zone', 'cert', 'dns', 'enabled', 'access', 'label', 'icon', 'admin', 'surface', 'account'],
  zone: ['managed', 'headTtl', 'soa', 'ns', 'mail', 'wildcard', 'acme', 'defaults', 'records'],
  cert: ['challenge', 'auto', 'domains'],
  gateway: ['fallback', 'proxies', 'acme'],
  bucket: [
    'host',
    'source',
    'root',
    'hosts',
    'enabled',
    'immutable',
    'list',
    'maxBytes',
    'maxObjects',
    'ttl',
    'cache',
    'access',
  ],
}
export const IDENT = /^[a-z0-9][a-z0-9._-]*$/
export const TAG = /^@[a-z0-9][a-z0-9._-]*$/
export const CAPABILITY = /^@[a-z0-9][a-z0-9._-]*:[a-z0-9][a-z0-9._-]*$/
export const BUCKET = /^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$/
export const STAMP = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$/
export const HTTP_URL = /^https?:\/\/[^\s/]+(?:\/\S*)?$/
export const LABEL = /^[a-z0-9_](?:[a-z0-9_-]{0,61}[a-z0-9_])?$/
export const OCTET = /^(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$/
