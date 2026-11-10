import { chmod, env, mkdir, readFile, writeFile } from '../io.js'
import { fetch } from '../http.js'
import { collect_files, push_bundle, by_path } from './bundle.js'
import { validateImportMap } from '../deploy/importmap.js'
import { generateDeployKey, signDeployToken } from '../deploy/auth.js'
import { create_config } from './config.js'
import { run_engine } from './engine.js'

const DEFAULT_ENTRY = 'index.js'
const DEFAULT_ROOT = '/_deploy'
const DEFAULT_TTL = 900
const DEPLOY_CAPS = ['diag']

const the_error = (error) => error
const as_empty = () => ''
const posix_join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const require_option = (value, name) => {
  if (typeof value !== 'string' || value === '') throw new Error('deploy: ' + name + ' is required')
  return value
}

const resolve_token = async (options) => {
  if (options.token) return options.token
  if (options.tokenFile) return (await readFile(options.tokenFile, { encoding: 'utf8' })).trim()
  if (options.tokenEnv) return require_option(env(options.tokenEnv), 'env ' + options.tokenEnv)
  throw new Error('deploy: --token, --token-file or --token-env is required')
}

const run_keygen = async (options) => {
  const out = options.out ?? '.'
  const { kid, privateJwk, publicJwk } = await generateDeployKey()
  await mkdir(out)
  const private_path = posix_join(out, 'deploy-key.json')
  const public_path = posix_join(out, 'deploy-key.pub.json')
  await writeFile(private_path, JSON.stringify(privateJwk, null, 2) + '\n')
  await chmod(private_path, 0o600)
  await writeFile(public_path, JSON.stringify({ keys: [publicJwk] }, null, 2) + '\n')
  console.error('private key: ' + private_path + ' (mode 0600)')
  console.log('public key id: ' + kid)
  console.log('public keys: ' + public_path)
}

const run_token = async (options) => {
  const key_path = require_option(options.key, 'key')
  const text = await readFile(key_path, { encoding: 'utf8' })
  const privateJwk = await Promise.resolve()
    .then(() => JSON.parse(text))
    .catch(the_error)
  if (privateJwk instanceof Error) throw new Error('deploy: key file is not valid JSON: ' + key_path)
  const token = await signDeployToken({
    privateJwk,
    scope: options.scope,
    cap: DEPLOY_CAPS,
    ttl: options.ttl ?? DEFAULT_TTL,
    issuer: options.issuer,
    audience: options.audience,
  })
  console.log(token)
}

const run_list = async (endpoint, token) => {
  const response = await fetch(endpoint, { headers: auth_headers(token) })
  if (!response.ok) throw await failure(response)
  await print_body(response)
}

const run_remove = async (endpoint, token, host) => {
  const url = endpoint + '?host=' + encodeURIComponent(host)
  const response = await fetch(url, { method: 'DELETE', headers: auth_headers(token) })
  console.log(response.status)
  if (!response.ok) throw await failure(response)
}

const run_upload = async (options, endpoint, token) => {
  const dir = require_option(options.dir, 'dir')
  const host = require_option(options.host, 'host')
  const entry = options.entry ?? DEFAULT_ENTRY
  const files = (await collect_files(dir)).sort(by_path)
  await validateImportMap(files)
  const response = await push_bundle({ endpoint, host, entry, token, files })
  const body = await print_body(response)
  if (body?.host) console.log('deployed ' + body.host)
}

const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

const failure = async (response) => {
  const text = await response.text().catch(as_empty)
  return new Error('deploy failed: ' + response.status + ' ' + text)
}

const print_body = async (response) => {
  const body = await response.json().catch(the_error)
  if (body instanceof Error) throw body
  console.log(JSON.stringify(body, null, 2))
  return body
}

const node_context = async (options) => {
  const config = create_config()
  const loaded = await config.load()
  if (!loaded.ok) throw new Error('deploy: ' + loaded.error)
  const resolved = options.context?.node == null
    ? config.resolve_node(options, loaded, 'deploy')
    : from_context(options.context.node, 'deployRoot')
  if (!resolved.ok) throw new Error('deploy: ' + describe(resolved))
  const token = await config.resolve_token({ ...options, operation: 'deploy' }, loaded, { name: resolved.name })
  if (!token.ok) throw new Error('deploy: ' + token.message + ' (run jsrex token mint ' + resolved.name + ')')
  return { endpoint: resolved.url + (options.root ?? resolved.root), token: token.token }
}

const from_context = (node, root) => ({ ok: true, name: node.name, url: node.url, root: node[root] })

const endpoint_context = async (options) => {
  if (options.node != null || options.to == null) return node_context(options)
  if (options.context?.node) {
    const node = options.context.node
    return { endpoint: node.url + (options.root ?? node.deployRoot), token: await resolve_token(options) }
  }
  const to = require_option(options.to, 'to').replace(/\/+$/, '')
  return { endpoint: to + (options.root ?? DEFAULT_ROOT), token: await resolve_token(options) }
}

const describe = (resolved) =>
  Array.isArray(resolved.nodes) && resolved.nodes.length > 0
    ? resolved.message + ': ' + resolved.nodes.join(', ')
    : resolved.message

const options = globalThis.__jsrexDeploy
if (!options) throw new Error('deploy: __jsrexDeploy is not set')

if (options.mode === 'keygen') await run_keygen(options)
else if (options.mode === 'token') await run_token(options)
else if (options.mode === 'engine') await run_engine(options)
else {
  const { endpoint, token } = await endpoint_context(options)
  if (options.mode === 'list') await run_list(endpoint, token)
  else if (options.mode === 'remove') await run_remove(endpoint, token, require_option(options.host, 'host'))
  else await run_upload(options, endpoint, token)
}
