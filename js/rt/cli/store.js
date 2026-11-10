import { readFile, writeFile } from '../io.js'
import { fetch as rt_fetch } from '../http.js'

const DEFAULT_URL = 'https://storage.hazel.example'
const DEFAULT_DELIMITER = '/'
const DEFAULT_MAX_KEYS = 1000
const DEFAULT_TYPE = 'application/octet-stream'
const STDOUT_PATH = '/dev/stdout'
const MISSING_CREDENTIALS =
  'store: credentials are required; pass --cookie/--cookie-file or --token/--token-file'

const the_error = (error) => error
const as_empty = () => ''

export const split_target = (target) => {
  if (typeof target !== 'string' || target === '') return new Error('store: a <bucket>/<key> target is required')
  const index = target.indexOf('/')
  if (index <= 0) return new Error('store: expected <bucket>/<key>, got ' + target)
  const bucket = target.slice(0, index)
  const key = target.slice(index + 1)
  if (key === '') return new Error('store: key is empty in ' + target)
  return { bucket, key }
}

export const encode_key = (key) =>
  key
    .split('/')
    .map((segment) => encodeURIComponent(segment))
    .join('/')

export const base_url = (options = {}, environment = () => undefined) => {
  const configured = options.url || environment('JSREX_STORE_URL') || DEFAULT_URL
  return String(configured).replace(/\/+$/, '')
}

export const bucket_url = (base, bucket) => base + '/' + encodeURIComponent(bucket) + '/'

export const object_url = (base, target) => {
  const parsed = split_target(target)
  if (parsed instanceof Error) return parsed
  return bucket_url(base, parsed.bucket) + encode_key(parsed.key)
}

export const list_url = (base, bucket, query = {}) => {
  const params = [
    'format=json',
    'prefix=' + encodeURIComponent(query.prefix ?? ''),
    'delimiter=' + encodeURIComponent(query.delimiter ?? DEFAULT_DELIMITER),
    'max-keys=' + encodeURIComponent(String(query.maxKeys ?? DEFAULT_MAX_KEYS)),
  ]
  return bucket_url(base, bucket) + '?' + params.join('&')
}

export const resolve_auth = async (options = {}, deps = {}) => {
  const environment = deps.env ?? (() => undefined)
  const io = io_of(deps)
  const cookie = await credential(options.cookie, options.cookieFile, 'JSREX_STORE_COOKIE', environment, io)
  if (cookie instanceof Error) return auth_failure('cookie', cookie)
  const token = await credential(options.token, options.tokenFile, 'JSREX_STORE_TOKEN', environment, io)
  if (token instanceof Error) return auth_failure('token', token)
  if (cookie === null && token === null) return { ok: false, error: MISSING_CREDENTIALS }
  const headers = {}
  if (cookie !== null) headers.cookie = cookie
  if (token !== null) headers.authorization = 'Bearer ' + token
  return { ok: true, headers }
}

export const run = async (options = {}, deps = {}) => {
  const print = deps.print ?? ((line) => console.log(line))
  const error = deps.error ?? ((line) => console.error(line))
  const base = base_url(options, deps.env)
  const verb = options.verb
  if (verb === 'url') return run_url(options, base, print)
  const auth = await resolve_auth(options, deps)
  if (!auth.ok) return auth
  const context = { options, deps, print, error, base, headers: auth.headers }
  if (verb === 'ls') return run_ls(context)
  if (verb === 'buckets') return run_buckets(context)
  if (verb === 'put') return run_put(context)
  if (verb === 'get') return run_get(context)
  if (verb === 'stat') return run_stat(context)
  if (verb === 'rm') return run_rm(context)
  if (verb === 'tree') return run_tree(context)
  return { ok: false, error: 'store: unknown verb ' + verb }
}

const io_of = (deps) => deps.io ?? { readFile, writeFile }

const credential = async (value, file, env_name, environment, io) => {
  if (typeof value === 'string' && value !== '') return value
  if (typeof file === 'string' && file !== '') return read_credential(io, file)
  const found = environment(env_name)
  return typeof found === 'string' && found !== '' ? found : null
}

const read_credential = async (io, path) => {
  const text = await io.readFile(path, { encoding: 'utf8' }).catch(the_error)
  return text instanceof Error ? text : text.trim()
}

const auth_failure = (kind, error) => ({
  ok: false,
  error: 'store: cannot read --' + kind + '-file: ' + error.message,
})

const run_url = (options, base, print) => {
  const url = object_url(base, options.operands?.[0])
  if (url instanceof Error) return { ok: false, error: url.message }
  if (options.json) print(JSON.stringify({ url }, null, 2))
  else print(url)
  return { ok: true, url }
}

const run_ls = async (context) => {
  const bucket = context.options.operands?.[0]
  if (typeof bucket !== 'string' || bucket === '') return run_buckets(context)
  return list_bucket(context, bucket, 'ls')
}

const run_tree = async (context) => list_bucket(context, context.options.operands?.[0], 'tree')

const run_buckets = async (context) => {
  const body = await read_json(context, context.base + '/?format=json', 'buckets')
  if (body instanceof Error) return { ok: false, error: body.message }
  const buckets = items_of(body.buckets ?? body.Buckets)
    .map(bucket_name)
    .filter(Boolean)
  if (context.options.json) {
    print_json(context, { buckets })
    return { ok: true, buckets }
  }
  for (const bucket of buckets) context.print(bucket)
  if (buckets.length === 0) context.print('(no buckets)')
  return { ok: true, buckets }
}

const list_bucket = async (context, bucket, verb) => {
  const options = context.options
  const url = list_url(context.base, bucket, {
    prefix: options.prefix ?? '',
    delimiter: verb === 'tree' ? '' : (options.delimiter ?? DEFAULT_DELIMITER),
    maxKeys: options.maxKeys ?? DEFAULT_MAX_KEYS,
  })
  const body = await read_json(context, url, verb)
  if (body instanceof Error) return { ok: false, error: body.message }
  return report_listing(context, bucket, body)
}

const report_listing = (context, bucket, body) => {
  const keys = items_of(body.keys ?? body.contents ?? body.Contents).map(object_entry)
  const prefixes = items_of(body.commonPrefixes ?? body.CommonPrefixes)
    .map(prefix_name)
    .filter(Boolean)
  const result = {
    bucket,
    prefix: context.options.prefix ?? '',
    keys,
    prefixes,
    truncated: Boolean(body.truncated ?? body.IsTruncated),
  }
  if (context.options.json) {
    print_json(context, result)
    return { ok: true, ...result }
  }
  for (const prefix of prefixes) context.print(prefix)
  for (const entry of keys) context.print(entry.key + ' ' + entry.size)
  if (keys.length === 0 && prefixes.length === 0) context.print('(empty)')
  return { ok: true, ...result }
}

const run_put = async (context) => {
  const [file, target] = context.options.operands ?? []
  if (typeof file !== 'string' || file === '' || typeof target !== 'string') {
    return { ok: false, error: 'store: put needs <file> <bucket>/<key>' }
  }
  const parsed = split_target(target)
  if (parsed instanceof Error) return { ok: false, error: parsed.message }
  const bytes = await read_source(context, file)
  if (bytes instanceof Error) return { ok: false, error: bytes.message }
  const headers = { 'content-type': context.options.type ?? DEFAULT_TYPE }
  const init = authorized(context, { method: 'PUT', body: bytes, headers })
  const response = await request(context, object_url(context.base, target), init)
  if (response instanceof Error) return { ok: false, error: 'store: put failed: ' + response.message }
  const text = await response.text().catch(as_empty)
  if (!response.ok) return { ok: false, error: failure('put', response.status, text) }
  const result = { bucket: parsed.bucket, key: parsed.key, etag: response.headers.get('etag'), status: response.status }
  if (context.options.json) {
    print_json(context, result)
    return { ok: true, ...result }
  }
  context.print(result.etag ?? 'put ' + target)
  return { ok: true, ...result }
}

const run_get = async (context) => {
  const target = context.options.operands?.[0]
  const parsed = split_target(target)
  if (parsed instanceof Error) return { ok: false, error: parsed.message }
  const response = await request(context, object_url(context.base, target), authorized(context))
  if (response instanceof Error) return { ok: false, error: 'store: get failed: ' + response.message }
  if (!response.ok) {
    const body = await response.text().catch(as_empty)
    const message = failure('get', response.status, body)
    context.error(message)
    return { ok: false, status: response.status, error: message }
  }
  const bytes = await response.bytes().catch(the_error)
  if (bytes instanceof Error) return { ok: false, error: 'store: get failed: ' + bytes.message }
  const out = typeof context.options.out === 'string' && context.options.out !== '' ? context.options.out : null
  if (out !== null) {
    const written = await write_bytes(context, out, bytes)
    if (written instanceof Error) return { ok: false, error: written.message }
  }
  const result = { bucket: parsed.bucket, key: parsed.key, size: bytes.byteLength, out }
  if (context.options.json) {
    print_json(context, result)
    return { ok: true, ...result }
  }
  if (out === null) {
    const piped = await stdout_bytes(context, bytes)
    if (piped instanceof Error) return { ok: false, error: piped.message }
  } else {
    context.print('wrote ' + out + ' (' + bytes.byteLength + ' bytes)')
  }
  return { ok: true, ...result }
}

const run_stat = async (context) => {
  const target = context.options.operands?.[0]
  const parsed = split_target(target)
  if (parsed instanceof Error) return { ok: false, error: parsed.message }
  const response = await request(context, object_url(context.base, target), authorized(context, { method: 'HEAD' }))
  if (response instanceof Error) return { ok: false, error: 'store: stat failed: ' + response.message }
  if (!response.ok) {
    const body = await response.text().catch(as_empty)
    return { ok: false, error: failure('stat', response.status, body) }
  }
  const result = {
    bucket: parsed.bucket,
    key: parsed.key,
    size: count_of(response.headers.get('content-length')),
    etag: response.headers.get('etag'),
    lastModified: response.headers.get('last-modified'),
    contentType: response.headers.get('content-type'),
  }
  if (context.options.json) {
    print_json(context, result)
    return { ok: true, ...result }
  }
  context.print('size ' + (result.size ?? '?'))
  context.print('etag ' + (result.etag ?? '-'))
  context.print('last-modified ' + (result.lastModified ?? '-'))
  context.print('content-type ' + (result.contentType ?? '-'))
  return { ok: true, ...result }
}

const run_rm = async (context) => {
  const target = context.options.operands?.[0]
  const parsed = split_target(target)
  if (parsed instanceof Error) return { ok: false, error: parsed.message }
  const response = await request(context, object_url(context.base, target), authorized(context, { method: 'DELETE' }))
  if (response instanceof Error) return { ok: false, error: 'store: rm failed: ' + response.message }
  const body = await response.text().catch(as_empty)
  if (!response.ok) return { ok: false, error: failure('rm', response.status, body) }
  const result = { bucket: parsed.bucket, key: parsed.key }
  if (context.options.json) {
    print_json(context, result)
    return { ok: true, ...result }
  }
  context.print('removed ' + target)
  return { ok: true, ...result }
}

const read_source = async (context, path) => {
  const bytes = await io_of(context.deps).readFile(path).catch(the_error)
  return bytes instanceof Error ? new Error('store: cannot read ' + path + ': ' + bytes.message) : bytes
}

const write_bytes = async (context, path, bytes) => {
  const written = await io_of(context.deps).writeFile(path, bytes).catch(the_error)
  return written instanceof Error ? new Error('store: cannot write ' + path + ': ' + written.message) : null
}

const stdout_bytes = async (context, bytes) => {
  const write = context.deps.stdout ?? ((value) => writeFile(STDOUT_PATH, value))
  const written = await Promise.resolve()
    .then(() => write(bytes))
    .catch(the_error)
  return written instanceof Error ? new Error('store: cannot write to stdout: ' + written.message) : null
}

const authorized = (context, init = {}) => ({
  ...init,
  headers: { ...context.headers, ...(init.headers ?? {}) },
})

const request = async (context, url, init) => (context.deps.fetch ?? rt_fetch)(url, init).catch(the_error)

const read_json = async (context, url, verb) => {
  const response = await request(context, url, authorized(context))
  if (response instanceof Error) return new Error('store: ' + verb + ' failed: ' + response.message)
  if (!response.ok) {
    const body = await response.text().catch(as_empty)
    return new Error(failure(verb, response.status, body))
  }
  const body = await response.json().catch(the_error)
  return body instanceof Error ? new Error('store: ' + verb + ' response is not JSON') : body
}

const failure = (verb, status, body) => 'store: ' + verb + ' failed: ' + status + (body === '' ? '' : ' ' + body)

const items_of = (value) => (Array.isArray(value) ? value : [])

const object_entry = (item) => ({
  key: String(item?.key ?? item?.Key ?? ''),
  size: Number(item?.size ?? item?.Size ?? 0),
})

const prefix_name = (item) => (typeof item === 'string' ? item : String(item?.prefix ?? item?.Prefix ?? ''))

const bucket_name = (item) =>
  (typeof item === 'string' ? item : String(item?.bucket ?? item?.name ?? item?.Name ?? ''))

const count_of = (value) => {
  if (value == null || value === '') return null
  const number = Number(value)
  return Number.isFinite(number) ? number : null
}

const print_json = (context, value) => {
  context.print(JSON.stringify(value, null, 2))
  return value
}

const options = globalThis.__jsrexStore
if (options) {
  const result = await run(options)
  if (!result.ok) throw new Error(result.error)
}
