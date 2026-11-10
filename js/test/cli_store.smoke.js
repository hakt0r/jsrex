import { test, assert } from 'test:runner'
import {
  base_url,
  encode_key,
  list_url,
  object_url,
  resolve_auth,
  run,
  split_target,
} from '../rt/cli/store.js'

const encoder = new TextEncoder()

const captured = () => {
  const lines = []
  const errors = []
  return {
    lines,
    errors,
    print: (line) => lines.push(line),
    error: (line) => errors.push(line),
  }
}

const environment = (values = {}) => (key) => values[key]

const fake_io = (files = {}) => {
  const data = new Map(Object.entries(files))
  const written = new Map()
  return {
    data,
    written,
    readFile: async (path) => (data.has(path) ? data.get(path) : Promise.reject(new Error('missing'))),
    writeFile: async (path, value) => { written.set(path, value) },
  }
}

const response = (status, body = '', headers = {}) => ({
  ok: status >= 200 && status < 300,
  status,
  headers: { get: (name) => headers[name.toLowerCase()] ?? null },
  text: async () => (typeof body === 'string' ? body : JSON.stringify(body)),
  json: async () => (typeof body === 'string' ? JSON.parse(body) : body),
  bytes: async () =>
    body instanceof Uint8Array ? body : encoder.encode(typeof body === 'string' ? body : JSON.stringify(body)),
})

const recorder = (reply) => {
  const calls = []
  const fetch = async (url, init = {}) => {
    calls.push({ url, init })
    return reply(url, init)
  }
  return { calls, fetch }
}

const deps = (extra = {}) => {
  const out = captured()
  return { out, deps: { print: out.print, error: out.error, ...extra } }
}

await test('split_target keeps every slash after the first', () => {
  assert.deepEqual(split_target('media/a/b/c.png'), { bucket: 'media', key: 'a/b/c.png' })
  assert.ok(split_target('media') instanceof Error)
  assert.ok(split_target('media/') instanceof Error)
  assert.ok(split_target('') instanceof Error)
})

await test('each key segment is URI-encoded', () => {
  assert.equal(encode_key('a b/c+d/ü'), 'a%20b/c%2Bd/%C3%BC')
  assert.equal(encode_key('plain/key.png'), 'plain/key.png')
})

await test('base URL falls back and strips trailing slashes', () => {
  assert.equal(base_url({}, environment()), 'https://storage.hazel.example')
  assert.equal(base_url({ url: 'https://store.example/' }, environment()), 'https://store.example')
  assert.equal(base_url({}, environment({ JSREX_STORE_URL: 'https://env.example///' })), 'https://env.example')
})

await test('object and listing URLs join and encode', () => {
  const obj = object_url('https://store.example', 'my bucket/a b/c.png')
  assert.equal(obj, 'https://store.example/my%20bucket/a%20b/c.png')
  const listing = list_url('https://store.example', 'media', { prefix: '2026/', delimiter: '/', maxKeys: 50 })
  assert.equal(listing, 'https://store.example/media/?format=json&prefix=2026%2F&delimiter=%2F&max-keys=50')
})

await test('auth accepts a cookie from the environment', async () => {
  const auth = await resolve_auth({}, { env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  assert.equal(auth.ok, true)
  assert.equal(auth.headers.cookie, 'sid=abc')
  assert.equal('authorization' in auth.headers, false)
})

await test('auth accepts a cookie file and trims it', async () => {
  const io = fake_io({ '/c': 'sid=file\n' })
  const auth = await resolve_auth({ cookieFile: '/c' }, { env: environment(), io })
  assert.equal(auth.ok, true)
  assert.equal(auth.headers.cookie, 'sid=file')
})

await test('auth accepts tokens for forward compatibility', async () => {
  const auth = await resolve_auth({ token: 'jwt' }, { env: environment() })
  assert.equal(auth.ok, true)
  assert.equal(auth.headers.authorization, 'Bearer jwt')
})

await test('both credentials are sent together', async () => {
  const auth = await resolve_auth({ cookie: 'sid=abc', token: 'jwt' }, { env: environment() })
  assert.equal(auth.headers.cookie, 'sid=abc')
  assert.equal(auth.headers.authorization, 'Bearer jwt')
})

await test('missing credentials fail clearly', async () => {
  const auth = await resolve_auth({}, { env: environment() })
  assert.equal(auth.ok, false)
  assert.match(auth.error, /credentials are required/)
  assert.match(auth.error, /--cookie/)
})

await test('url needs no credential and prints the object URL', async () => {
  const { out, deps: options } = deps()
  const result = await run({ verb: 'url', operands: ['media/logo.png'], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.equal(result.url, 'https://store.example/media/logo.png')
  assert.equal(out.lines[0], 'https://store.example/media/logo.png')
})

await test('ls prints keys, sizes and prefixes', async () => {
  const body = {
    Contents: [{ Key: 'a.txt', Size: 12 }, { key: 'b/c.png', size: 3 }],
    CommonPrefixes: [{ Prefix: 'dir/' }],
    IsTruncated: false,
  }
  const rec = recorder(() => response(200, body))
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run({ verb: 'ls', operands: ['media'], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.deepEqual(result.keys, [{ key: 'a.txt', size: 12 }, { key: 'b/c.png', size: 3 }])
  assert.deepEqual(result.prefixes, ['dir/'])
  assert.ok(out.lines.includes('a.txt 12'))
  assert.ok(out.lines.includes('b/c.png 3'))
  assert.ok(out.lines.includes('dir/'))
  assert.equal(rec.calls[0].url, 'https://store.example/media/?format=json&prefix=&delimiter=%2F&max-keys=1000')
  assert.equal(rec.calls[0].init.headers.cookie, 'sid=abc')
})

await test('ls without a bucket lists buckets', async () => {
  const rec = recorder(() => response(200, { Buckets: [{ Name: 'media' }, 'logs'] }))
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run({ verb: 'ls', operands: [], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.deepEqual(result.buckets, ['media', 'logs'])
  assert.deepEqual(out.lines, ['media', 'logs'])
  assert.equal(rec.calls[0].url, 'https://store.example/?format=json')
})

await test('put uploads bytes with a content type and prints the ETag', async () => {
  const io = fake_io({ 'logo.png': encoder.encode('png-bytes') })
  const rec = recorder(() => response(200, '', { etag: '"abc123"' }))
  const { out, deps: options } = deps({ io, fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run(
    { verb: 'put', operands: ['logo.png', 'media/logo.png'], type: 'image/png', url: 'https://store.example' },
    options,
  )
  assert.equal(result.ok, true)
  assert.equal(result.etag, '"abc123"')
  assert.equal(out.lines[0], '"abc123"')
  assert.equal(rec.calls[0].url, 'https://store.example/media/logo.png')
  assert.equal(rec.calls[0].init.method, 'PUT')
  assert.equal(rec.calls[0].init.headers['content-type'], 'image/png')
  assert.ok(rec.calls[0].init.body instanceof Uint8Array)
})

await test('get writes bytes to a file', async () => {
  const io = fake_io()
  const rec = recorder(() => response(200, encoder.encode('hello')))
  const { deps: options } = deps({ io, fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run(
    { verb: 'get', operands: ['media/a.txt'], out: 'a.txt', url: 'https://store.example' },
    options,
  )
  assert.equal(result.ok, true)
  assert.equal(result.size, 5)
  assert.equal(new TextDecoder().decode(io.written.get('a.txt')), 'hello')
})

await test('get streams bytes to stdout when -o is absent', async () => {
  const rec = recorder(() => response(200, encoder.encode('hello')))
  const piped = []
  const { deps: options } = deps({
    fetch: rec.fetch,
    env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }),
    stdout: async (bytes) => { piped.push(bytes) },
  })
  const result = await run({ verb: 'get', operands: ['media/a.txt'], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.equal(new TextDecoder().decode(piped[0]), 'hello')
})

await test('tree lists every key without a delimiter', async () => {
  const rec = recorder(() => response(200, { Contents: [{ Key: 'a/b.txt', Size: 1 }] }))
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run(
    { verb: 'tree', operands: ['media'], prefix: 'a/', url: 'https://store.example' },
    options,
  )
  assert.equal(result.ok, true)
  assert.ok(out.lines.includes('a/b.txt 1'))
  assert.match(rec.calls[0].url, /delimiter=&/)
  assert.match(rec.calls[0].url, /prefix=a%2F/)
})

await test('get reports a non-2xx status and body on stderr', async () => {
  const rec = recorder(() => response(404, 'missing object'))
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run({ verb: 'get', operands: ['media/a.txt'], url: 'https://store.example' }, options)
  assert.equal(result.ok, false)
  assert.match(result.error, /404/)
  assert.match(result.error, /missing object/)
  assert.equal(out.errors.length, 1)
  assert.match(out.errors[0], /missing object/)
})

await test('stat uses HEAD and prints metadata', async () => {
  const rec = recorder(() =>
    response(200, '', {
      'content-length': '42',
      etag: '"xyz"',
      'last-modified': 'Tue, 01 Oct 2026 00:00:00 GMT',
      'content-type': 'image/png',
    }),
  )
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run({ verb: 'stat', operands: ['media/logo.png'], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.equal(result.size, 42)
  assert.equal(result.etag, '"xyz"')
  assert.equal(rec.calls[0].init.method, 'HEAD')
  assert.ok(out.lines.includes('size 42'))
  assert.ok(out.lines.includes('content-type image/png'))
})

await test('rm uses DELETE', async () => {
  const rec = recorder(() => response(204, ''))
  const { out, deps: options } = deps({ fetch: rec.fetch, env: environment({ JSREX_STORE_COOKIE: 'sid=abc' }) })
  const result = await run({ verb: 'rm', operands: ['media/logo.png'], url: 'https://store.example' }, options)
  assert.equal(result.ok, true)
  assert.equal(rec.calls[0].init.method, 'DELETE')
  assert.equal(out.lines[0], 'removed media/logo.png')
})

await test('a run without credentials fails before any request', async () => {
  const rec = recorder(() => response(200, {}))
  const { deps: options } = deps({ fetch: rec.fetch, env: environment() })
  const result = await run({ verb: 'ls', operands: ['media'], url: 'https://store.example' }, options)
  assert.equal(result.ok, false)
  assert.match(result.error, /credentials are required/)
  assert.equal(rec.calls.length, 0)
})
