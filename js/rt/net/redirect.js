// rt:net redirect rules — WHATWG Fetch method, body and credential semantics.

import { Headers } from './headers.js'
import { Request } from './request.js'

const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308])
const SAFE_METHODS = new Set(['GET', 'HEAD'])
const CONTENT_HEADERS = ['content-encoding', 'content-language', 'content-length', 'content-location', 'content-type']
const CREDENTIAL_HEADERS = ['authorization', 'cookie']

export const MAX_REDIRECTS = 20

export const isRedirect = (status) => REDIRECT_STATUSES.has(status)

export function nextRedirectRequest(request, response) {
  const target = resolveTarget(response.headers.get('location'), request.url)
  if (target === null) return null
  const method = redirectMethod(response.status, request.method)
  if (isDowngrade(request.url, target) && !SAFE_METHODS.has(method)) return null
  const headers = redirectHeaders(request, target, method)
  const body = method === request.method ? request.bodyBytes : null
  return new Request(target, { method, headers, body, redirect: request.redirect })
}

const resolveTarget = (location, base) => {
  if (location === null) return null
  const target = globalThis.URL.parse(location, base)
  if (target === null) return null
  if (target.protocol !== 'http:' && target.protocol !== 'https:') return null
  return target.href
}

const redirectMethod = (status, method) => {
  if (status === 303 && !SAFE_METHODS.has(method)) return 'GET'
  if ((status === 301 || status === 302) && method === 'POST') return 'GET'
  return method
}

const redirectHeaders = (request, target, method) => {
  const headers = new Headers(request.headers)
  if (method !== request.method) {
    for (const name of CONTENT_HEADERS) headers.delete(name)
  }
  if (!sameOrigin(request.url, target)) {
    for (const name of CREDENTIAL_HEADERS) headers.delete(name)
  }
  return headers
}

const sameOrigin = (left, right) => {
  const a = globalThis.URL.parse(left)
  const b = globalThis.URL.parse(right)
  return a !== null && b !== null && a.origin === b.origin
}

const isDowngrade = (from, to) => {
  const source = globalThis.URL.parse(from)
  const target = globalThis.URL.parse(to)
  return source !== null && target !== null && source.protocol === 'https:' && target.protocol === 'http:'
}
