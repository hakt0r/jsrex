import { readFile } from '../io.js'
import { transform } from '../jsx.js'
import { Response } from '../net/response.js'
import { staticHandler, body_of } from './static.js'

const JAVASCRIPT = { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-store' }
const STYLE = { 'content-type': 'text/css; charset=utf-8', 'cache-control': 'no-store' }
const FONT = {
  'content-type': 'font/ttf',
  'cache-control': 'public, max-age=86400',
  'cross-origin-resource-policy': 'same-origin',
}
const FONT_WOFF2 = { ...FONT, 'content-type': 'font/woff2' }

const SHARED = /^\/_shared\//
const RUNTIME = /^\/preact\//
const MODULE = /\.m?js$/
const UNCACHED = /\.(?:m?js|css|jsx)$/
const TYPES = { js: JAVASCRIPT, mjs: JAVASCRIPT, css: STYLE }

const the_error = (error) => error
const not_found = () => new Response('Not Found', { status: 404 })
const unsafe = (path) => path.includes('..') || path.includes('\0')
const path_of = (request) => new URL(request.url, 'http://app.local').pathname
const headers_of = (path) => TYPES[path.split('.').pop()] ?? JAVASCRIPT
const source_of = (path) => readFile(path, { encoding: 'utf8' }).catch(the_error)

const shared_files = ({ base, shared }) => ({
  '/menu.js': { path: `${base}/_shared/registry/menu.js`, headers: JAVASCRIPT },
  '/menu.css': { path: `${base}/_shared/registry/menu.css`, headers: STYLE },
  '/tailwind.css': { path: `${base}/_shared/tailwind.css`, headers: STYLE },
  '/nerd-font.ttf': { path: `${shared}/nerd-font.ttf`, headers: FONT },
  '/nerd-font.woff2': { path: `${shared}/nerd-font.woff2`, headers: FONT_WOFF2 },
})

const module_of = async (path) => {
  if (unsafe(path)) return not_found()
  const source = await source_of(path)
  if (source instanceof Error) return not_found()
  const code = await transform(source, path, '/preact').catch(the_error)
  if (code instanceof Error) return new Response(code.message, { status: 500 })
  return new Response(code, { headers: JAVASCRIPT })
}

const runtime_of = async (shared, path) => {
  const name = path.replace(/^\/preact/, '')
  const target = `${shared}/preact${MODULE.test(name) ? name : `${name}.js`}`
  const source = await source_of(target)
  return source instanceof Error ? not_found() : new Response(source, { headers: JAVASCRIPT })
}

const shared_of = async (base, path) => {
  const target = `${base}${path}`
  if (unsafe(target)) return not_found()
  if (path.endsWith('.jsx')) return module_of(target)
  const source = await source_of(target)
  return source instanceof Error ? not_found() : new Response(source, { headers: headers_of(path) })
}

const file_of = async (spec) => {
  const body = await body_of(spec.path)
  return body === null ? not_found() : new Response(body, { headers: spec.headers ?? headers_of(spec.path) })
}

const without_cache = (response, noStore) => {
  if (response === null) return not_found()
  if (noStore) response.headers.set('cache-control', 'no-store')
  return response
}

/**
 * Serve a browser app: `.jsx` modules transformed on request, the shared client
 * tree at `/_shared/`, the `/preact` runtime, and static files from `root`.
 * Override or add single files with `files` (`{ '/path': { path, headers? } }`)
 * and extend the static fallback with `fallback(request, path)`; return `null`
 * there to continue to `staticHandler(root)`.
 */
export const assetHandler = ({ root, shared, base = root, files = {}, fallback = null, noStore = false }) => {
  const public_assets = staticHandler(root)
  const special = { ...shared_files({ base, shared }), ...files }
  return async (request) => {
    const path = path_of(request)
    const spec = special[path]
    if (spec !== undefined) return without_cache(await file_of(spec), noStore)
    if (SHARED.test(path)) return without_cache(await shared_of(base, path), noStore)
    if (RUNTIME.test(path)) return without_cache(await runtime_of(shared, path), noStore)
    if (path.endsWith('.jsx')) return without_cache(await module_of(`${root}${path}`), noStore)
    const extra = fallback === null ? null : await fallback(request, path)
    const response = extra ?? (await public_assets(request))
    return without_cache(response, noStore || UNCACHED.test(path))
  }
}
