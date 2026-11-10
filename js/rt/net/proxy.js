// rt:net proxy — forward requests upstream without buffering either body.

import { Headers } from './headers.js'
import { Response } from './response.js'
import { fetch } from '../http/fetch.js'

const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }
const BODYLESS_METHODS = new Set(['GET', 'HEAD'])
const HOP_BY_HOP = new Set([
  'connection',
  'keep-alive',
  'proxy-authenticate',
  'proxy-authorization',
  'te',
  'trailer',
  'transfer-encoding',
  'upgrade',
])

const the_error = (error) => error
const bad_gateway = () => new Response('bad gateway\n', { status: 502, headers: TEXT_HEADERS })

export function proxy(target, options = {}) {
  const base = trim_trailing_slash(String(target))
  const strip = options.stripPrefix ?? null
  return (request) => forward(request, base, strip)
}

const forward = async (request, base, strip) => {
  const url = upstream_url(request, base, strip)
  const upstream = await fetch(url, request_init(request)).catch(the_error)
  if (upstream instanceof Error) return bad_gateway()
  return upstream_response(upstream)
}

const request_init = (request) => ({
  method: request.method,
  headers: request_headers(request.headers),
  body: request_body(request),
  redirect: 'manual',
})

const request_body = (request) =>
  BODYLESS_METHODS.has(request.method) ? undefined : request._bodyStream() ?? request.bodyBytes ?? undefined

const upstream_url = (request, base, strip) => {
  const url = new URL(request.url, 'http://jsrex.local')
  return base + strip_path(url.pathname, strip) + url.search
}

const strip_path = (path, prefix) => {
  if (prefix == null) return path
  const normalized = trim_trailing_slash(String(prefix))
  if (!path.startsWith(normalized)) return path
  const rest = path.slice(normalized.length)
  return rest.startsWith('/') ? rest : '/' + rest
}

const request_headers = (source) => {
  const headers = filter_headers(source)
  headers.delete('host')
  return headers
}

const filter_headers = (source) => {
  const headers = new Headers(source)
  for (const name of HOP_BY_HOP) headers.delete(name)
  return headers
}

// Relay the upstream body as a stream: the server pulls it backpressured, so a
// large or slowly-produced upstream never sits whole in memory. `fetch` has
// already decoded any content encoding, so the original length is dropped.
const upstream_response = (upstream) =>
  new Response(upstream.body, {
    status: upstream.status,
    statusText: upstream.statusText,
    headers: response_headers(upstream.headers),
  })

// `fetch` negotiates a compressed encoding and decodes the body, so the original
// `content-*` headers now describe bytes we no longer carry; drop them and let
// the server measure the decoded body.
const response_headers = (source) => {
  const headers = filter_headers(source)
  headers.delete('content-encoding')
  headers.delete('content-length')
  headers.delete('transfer-encoding')
  return headers
}

const trim_trailing_slash = (value) => value.replace(/\/+$/, '')
