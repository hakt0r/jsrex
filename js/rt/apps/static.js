import { readFile, stat } from '../io.js'
import { file } from '../net/file.js'
import { Response } from '../net/response.js'

const SERVED_METHODS = new Set(['GET', 'HEAD'])
const HEX_PAIR = /^[0-9A-Fa-f]{2}$/
const UTF8 = new TextEncoder()
const TEXT = new TextDecoder()

const CONTENT_TYPES = new Map([
  ['html', 'text/html; charset=utf-8'],
  ['css', 'text/css; charset=utf-8'],
  ['js', 'text/javascript; charset=utf-8'],
  ['mjs', 'text/javascript; charset=utf-8'],
  ['json', 'application/json; charset=utf-8'],
  ['map', 'application/json; charset=utf-8'],
  ['svg', 'image/svg+xml'],
  ['png', 'image/png'],
  ['jpg', 'image/jpeg'],
  ['jpeg', 'image/jpeg'],
  ['gif', 'image/gif'],
  ['webp', 'image/webp'],
  ['ico', 'image/x-icon'],
  ['woff2', 'font/woff2'],
  ['txt', 'text/plain; charset=utf-8'],
  ['wasm', 'application/wasm'],
])

const the_error = (error) => error

const RANGE = /^bytes=(\d*)-(\d*)$/

/** A compiled bundle's files are embedded, so a disk handle has no size: answer from the asset table instead. */
export const body_of = async (path) => {
  const handle = file(path)
  if (handle.size !== null) return handle
  const bytes = await readFile(path).catch(the_error)
  return bytes instanceof Error ? null : bytes
}

const byte_at = (path, index) => {
  const pair = path.slice(index + 1, index + 3)
  return HEX_PAIR.test(pair) ? parseInt(pair, 16) : null
}

const decode_path = (path) => {
  const bytes = []
  for (let index = 0; index < path.length; index += 1) {
    if (path[index] !== '%') {
      bytes.push(...UTF8.encode(path[index]))
      continue
    }
    const byte = byte_at(path, index)
    if (byte === null) return null
    bytes.push(byte)
    index += 2
  }
  return TEXT.decode(Uint8Array.from(bytes))
}

const unsafe = (path) => path.split('/').includes('..') || path.includes('\0')

const join = (dir, name) => (dir === '/' ? `/${name}` : `${dir}/${name}`)

const path_candidates = (dir, pathname) => {
  const relative = pathname.replace(/^\/+|\/+$/g, '')
  if (relative === '') return [join(dir, 'index.html')]
  const exact = join(dir, relative)
  return [exact, join(exact, 'index.html')]
}

const request_path = (url) => {
  const decoded = decode_path(new URL(url, 'http://jsrex.local').pathname)
  if (decoded === null || unsafe(decoded)) return null
  return decoded
}

const resolve_file = async (dir, pathname) => {
  for (const candidate of path_candidates(dir, pathname)) {
    const info = await stat(candidate).catch(the_error)
    if (!(info instanceof Error) && info.is_file === true) return { path: candidate, size: info.size }
  }
  return null
}

const extension = (path) => {
  const dot = path.lastIndexOf('.')
  return dot === -1 ? '' : path.slice(dot + 1).toLowerCase()
}

const content_type = (path) => CONTENT_TYPES.get(extension(path)) ?? 'application/octet-stream'

const suffix_range = (length, size) =>
  !Number.isSafeInteger(length) || length <= 0 || size === 0
    ? { unsatisfiable: true }
    : { start: Math.max(0, size - length), end: size - 1 }

const open_range = (start, last, size) => {
  if (!Number.isSafeInteger(start)) return null
  if (start >= size) return { unsatisfiable: true }
  if (last === null) return { start, end: size - 1 }
  if (!Number.isSafeInteger(last) || last < start) return null
  return { start, end: Math.min(last, size - 1) }
}

const range_of = (header, size) => {
  if (typeof header !== 'string') return null
  const match = RANGE.exec(header.trim())
  if (match === null) return null
  const [, first, last] = match
  if (first === '' && last === '') return null
  if (first === '') return suffix_range(Number(last), size)
  return open_range(Number(first), last === '' ? null : Number(last), size)
}

const range_headers = (type, range, size) => ({
  'content-type': type,
  'accept-ranges': 'bytes',
  'content-range': `bytes ${range.start}-${range.end}/${size}`,
  'content-length': String(range.end - range.start + 1),
})

const range_body = async (target, range) => {
  const body = await body_of(target.path)
  if (body === null) return null
  const bytes = body.__jsrexFile === true ? await readFile(target.path).catch(the_error) : body
  if (bytes instanceof Error || !(bytes instanceof Uint8Array)) return null
  const slice = bytes.slice(range.start, range.end + 1)
  if (typeof bytes.release === 'function') bytes.release()
  return slice
}

const ranged = async (request, target, type, range) => {
  const headers = range_headers(type, range, target.size)
  if (request.method === 'HEAD') return new Response(null, { status: 206, headers })
  const body = await range_body(target, range)
  if (body === null) return Response.text('Not Found', { status: 404 })
  return new Response(body, { status: 206, headers })
}

const unsatisfiable = (size) =>
  new Response(null, {
    status: 416,
    headers: { 'accept-ranges': 'bytes', 'content-range': `bytes */${size}` },
  })

export const staticHandler = (dir) => async (request) => {
  if (!SERVED_METHODS.has(request.method)) return Response.text('Method Not Allowed', { status: 405 })
  const pathname = request_path(request.url)
  if (pathname === null) return Response.text('Not Found', { status: 404 })
  const target = await resolve_file(dir, pathname)
  if (target === null) return Response.text('Not Found', { status: 404 })
  const type = content_type(target.path)
  const range = range_of(request.headers.get('range'), target.size)
  if (range?.unsatisfiable === true) return unsatisfiable(target.size)
  if (range !== null) return ranged(request, target, type, range)
  const headers = { 'content-type': type, 'accept-ranges': 'bytes' }
  if (request.method === 'HEAD') {
    return new Response(null, { status: 200, headers: { ...headers, 'content-length': String(target.size) } })
  }
  const body = await body_of(target.path)
  if (body === null) return Response.text('Not Found', { status: 404 })
  return new Response(body, { status: 200, headers })
}
