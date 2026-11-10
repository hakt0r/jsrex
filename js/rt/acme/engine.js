import { chmod, mkdir, readFile, writeFile } from '../io.js'
import { op } from './op.js'
import { load_account } from './account.js'
import { b64url } from './base64.js'
import { challenge_server, webrootProvider } from './challenge.js'
import { dnsProvider } from './challenge-dns.js'
import { create_client, get_json } from './client.js'
import { thumbprint } from './jws.js'

const STAGING = 'https://acme-staging-v02.api.letsencrypt.org/directory'
const PRODUCTION = 'https://acme-v02.api.letsencrypt.org/directory'
const CSR_OP = 'op_core_dev_csr'
const CACHE = 'acme.json'
const CHALLENGE_PORT = 80
const RENEW_AFTER = 30 * 86_400_000
const TIMEOUT = 120_000
const EVERY = 1_000

const as_null = () => null
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const encoder = new TextEncoder()

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

const directory_of = (options) =>
  options.directory ?? (options.production === true ? PRODUCTION : STAGING)

const challenge_config = (options) => {
  const value = options.challenge
  const base = typeof value === 'string' ? { type: value } : (value ?? {})
  return { ...base, hook: base.hook ?? options.hook, wait: base.wait ?? options.wait }
}

export const challengeType = (names, options = {}) => challenge_type(names, options)

const challenge_type = (names, options) => {
  const config = challenge_config(options)
  if (config.type === 'http-01' || config.type === 'dns-01') return config.type
  if (config.hook != null || config.exec != null || typeof config.present === 'function') return 'dns-01'
  return names.some((name) => name.startsWith('*.')) ? 'dns-01' : 'http-01'
}

const renew_after = (value) => {
  const ms = Number(value ?? RENEW_AFTER)
  return Number.isFinite(ms) && ms > 0 ? ms : RENEW_AFTER
}

const legacy_path = (dir) => `${dir}/${CACHE}`

const hex = (bytes) => [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('')

const cache_path = async (dir, names, directory) => {
  const text = `${directory}\n${[...names].sort().join('\n')}`
  const digest = await crypto.subtle.digest('SHA-256', encoder.encode(text))
  return `${dir}/acme-${hex(new Uint8Array(digest)).slice(0, 16)}.json`
}

const same_names = (saved, names) =>
  Array.isArray(saved?.names) &&
  saved.names.length === names.length &&
  names.every((name) => saved.names.includes(name))

const read_one = async (path, names, directory, window) => {
  const text = await readFile(path, { encoding: 'utf8' }).catch(as_null)
  const saved = parse(text)
  if (saved?.cert == null || saved?.key == null) return null
  if (!same_names(saved, names) || saved.directory !== directory) return null
  return Date.now() - Number(saved.issuedAt ?? 0) < window ? saved : null
}

const read_cache = async (dir, names, directory, window) => {
  const current = await read_one(await cache_path(dir, names, directory), names, directory, window)
  return current ?? (await read_one(legacy_path(dir), names, directory, window))
}

const result = (saved, renewed) => ({
  tls: { cert: saved.cert, key: saved.key },
  cert: saved.cert,
  key: saved.key,
  names: saved.names,
  directory: saved.directory,
  challenge: saved.challenge,
  renewAt: saved.renewAt,
  renewed,
})

const register = async (client, account, options) => {
  if (account.kid) return account.kid
  const payload = { termsOfServiceAgreed: true }
  if (options.email) payload.contact = [`mailto:${options.email}`]
  const created = await client.post_with_jwk(client.directory.newAccount, payload)
  return created.response.headers.get('location')
}

const detail_of = (value) => {
  if (value?.error?.detail) return value.error.detail
  const inner = (value?.challenges ?? [])
    .map((challenge) => challenge.error?.detail)
    .filter(Boolean)
    .join('; ')
  return inner || 'authorization failed'
}

const poll = async (read, done) => {
  const deadline = Date.now() + TIMEOUT
  while (Date.now() < deadline) {
    const value = await read()
    if (done(value)) return value
    if (value?.status === 'invalid') throw new Error(`acme: ${detail_of(value)}`)
    await sleep(EVERY)
  }
  throw new Error('acme: timed out waiting for the CA')
}

const authorization = async (client, url) => ({ ...(await client.post_as_get(url)).value, url })

const challenge_pairs = async (client, order, type) => {
  const authz = await Promise.all(order.authorizations.map((url) => authorization(client, url)))
  const pending = authz.filter((entry) => entry.status !== 'valid')
  const offered = [...new Set(pending.flatMap((entry) => (entry.challenges ?? []).map((challenge) => challenge.type)))]
  const pairs = pending.flatMap((entry) =>
    (entry.challenges ?? []).filter((challenge) => challenge.type === type).map((challenge) => ({
      authz: entry,
      challenge,
    })),
  )
  if (pairs.length === 0 && pending.length > 0) {
    throw new Error(`acme: the CA offered no ${type} challenge (offered: ${offered.join(', ') || 'none'})`)
  }
  return pairs
}

const answer_http = async (client, pair) => {
  if (pair.authz.status === 'valid') return
  await client.post(pair.challenge.url, {})
  await poll(() => authorization(client, pair.authz.url), (value) => value.status === 'valid')
}

const txt_value = async (token, thumb) => {
  const digest = await crypto.subtle.digest('SHA-256', encoder.encode(`${token}.${thumb}`))
  return b64url(new Uint8Array(digest))
}

const dns_entry = (pair, value) => {
  const domain = String(pair.authz.identifier?.value ?? pair.authz.identifier).replace(/^\*\./, '')
  return {
    domain,
    record: `_acme-challenge.${domain}`,
    value,
    token: pair.challenge.token,
    wildcard: pair.authz.wildcard === true,
  }
}

const answer_dns = async (client, pairs, thumb, provider, log) => {
  const pending = pairs.filter((pair) => pair.authz.status !== 'valid')
  const rows = []
  for (const pair of pending) {
    const value = await txt_value(pair.challenge.token, thumb)
    rows.push({ pair, entry: dns_entry(pair, value) })
  }
  for (const { entry } of rows) await provider.present(entry)
  try {
    for (const { pair } of rows) await client.post(pair.challenge.url, {})
    for (const { pair } of rows) {
      await poll(() => authorization(client, pair.authz.url), (value) => value.status === 'valid')
    }
  } finally {
    for (const { entry } of rows) {
      await provider.cleanup(entry).catch((error) => log(`acme: cleanup failed: ${error.message}`))
    }
  }
}

const challenge_tokens = (pairs, thumb) =>
  new Map(pairs.map(({ challenge }) => [challenge.token, `${challenge.token}.${thumb}`]))

const publish = async (provider, tokens) => {
  for (const [token, key] of tokens) await provider.present({ token, key })
}

const unpublish = async (provider, tokens, log) => {
  for (const token of tokens.keys()) {
    await provider.cleanup({ token }).catch((error) => log(`acme: cleanup failed: ${error.message}`))
  }
}

const authorize_webroot = async (client, pairs, tokens, options) => {
  const provider = webrootProvider(options.challenge.webroot)
  await publish(provider, tokens)
  try {
    options.log(`acme: answering http-01 via ${options.challenge.webroot}`)
    for (const pair of pairs) await answer_http(client, pair)
  } finally {
    await unpublish(provider, tokens, options.log)
  }
}

const authorize_ephemeral = async (client, pairs, tokens, options) => {
  options.log(`acme: answering http-01 on :${options.port}`)
  const server = challenge_server(tokens, options.port)
  try {
    for (const pair of pairs) await answer_http(client, pair)
  } finally {
    server.close()
  }
}

const authorize = async (client, pairs, type, options, thumb) => {
  if (pairs.length === 0) return
  if (type === 'http-01') {
    const tokens = challenge_tokens(pairs, thumb)
    return options.challenge.webroot
      ? authorize_webroot(client, pairs, tokens, options)
      : authorize_ephemeral(client, pairs, tokens, options)
  }
  const provider = dnsProvider(options.challenge)
  options.log(`acme: answering dns-01 (${pairs.length} record${pairs.length === 1 ? '' : 's'})`)
  await answer_dns(client, pairs, thumb, provider, options.log)
}

const issue = async (client, account, options) => {
  const created = await client.post(client.directory.newOrder, {
    identifiers: options.names.map((value) => ({ type: 'dns', value })),
  })
  const order = created.value
  const order_url = created.response.headers.get('location') ?? order.url
  const thumb = await thumbprint(account.jwk)
  const pairs = await challenge_pairs(client, order, options.type)
  const csr = op(CSR_OP, options.dir, options.names)
  await authorize(client, pairs, options.type, options, thumb)
  await client.post(order.finalize, { csr: b64url(Uint8Array.from(csr.csr)) })
  const done = await poll(
    () => client.post_as_get(order_url).then((response) => response.value),
    (value) => value.status === 'valid',
  )
  const cert = (await client.post_as_get_text(done.certificate)).value
  return { cert, key: csr.key, challenge: options.type }
}

export async function acmeCertificate(options = {}) {
  const names = [...new Set((options.names ?? []).map(String).map((name) => name.trim()).filter(Boolean))]
  if (names.length === 0) throw new Error('acme: no domains to certify')
  const dir = options.dir
  if (dir == null || String(dir) === '') throw new Error('acme: dir is required')
  await mkdir(dir)
  const directory = directory_of(options)
  const type = challenge_type(names, options)
  const window = renew_after(options.renewAfter)
  const cached = options.force === true ? null : await read_cache(dir, names, directory, window)
  if (cached !== null) return result(cached, false)
  const meta = await get_json(directory)
  const account = await load_account(dir, directory)
  const client = create_client({ directory: meta, account })
  account.kid = await register(client, account, options)
  await account.save(account.kid)
  const log = options.log ?? ((message) => console.error(message))
  const issued = await issue(client, account, {
    names,
    email: options.email,
    port: Number(options.port ?? CHALLENGE_PORT),
    dir,
    log,
    type,
    challenge: { ...challenge_config(options), type },
  })
  const saved = {
    names,
    key: issued.key,
    cert: issued.cert,
    issuedAt: Date.now(),
    renewAt: Date.now() + window,
    directory,
    challenge: issued.challenge,
  }
  const cache = await cache_path(dir, names, directory)
  await writeFile(cache, JSON.stringify(saved))
  await chmod(cache, 0o600)
  return result(saved, true)
}
