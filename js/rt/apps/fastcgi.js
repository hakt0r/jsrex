import { Response } from '../net/response.js'

import { cgiEnv, split_head } from './cgi-shared.js'

const OP = 'op_fcgi_request'
const BODYLESS = new Set(['GET', 'HEAD'])
const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }

const the_error = (error) => error
const message_of = (error) => (error instanceof Error ? error.message : String(error))

export function fastCgiHandler(options) {
  const { socket, script, env = {}, before, timeout } = options
  if (typeof socket !== 'string' || socket.length === 0) throw new TypeError('fastCgiHandler: socket is required')
  if (typeof script !== 'string' || script.length === 0) throw new TypeError('fastCgiHandler: script is required')
  return (request) => handle(request, { socket, script, env, before, timeout })
}

async function handle(request, options) {
  const url = new URL(request.url, 'http://cgi.local')
  const env = { ...cgiEnv(request, url), SCRIPT_FILENAME: options.script, ...options.env }
  if (options.before) {
    const early = await Promise.resolve()
      .then(() => options.before({ request, env, url }))
      .catch(the_error)
    if (early instanceof Response) return early
    if (early instanceof Error) return failure(early)
  }
  const stdin = BODYLESS.has(request.method)
    ? new Uint8Array(0)
    : await request.bytes().catch(the_error)
  if (stdin instanceof Error) return failure(stdin)
  const reply = await globalThis.core
    .op(OP, { socket: options.socket, params: Object.entries(env), stdin, timeout_ms: options.timeout })
    .catch(the_error)
  if (reply instanceof Error) return failure(reply)
  // A native op hands back `Uint8Array`s; the `rt:fcgi` module returns the same
  // reply as JSON, where bytes decode to arrays. Accept both.
  const bytes = (value) => (value instanceof Uint8Array ? value : Uint8Array.from(value ?? []))
  const stdout = bytes(reply.stdout)
  const stderr = bytes(reply.stderr)
  if (reply.protocol_status !== 0) {
    return failure(new Error(`fastcgi: protocol_status ${reply.protocol_status}`), stderr)
  }
  if (stderr.length > 0) console.error('fcgi:', new TextDecoder().decode(stderr).trim())
  const head = split_head(stdout)
  if (head === null) return failure(new Error('fastcgi: no response headers'), stderr)
  return new Response(head.body, { status: head.status, headers: head.headers })
}

function failure(error, detail = '') {
  const text = new TextDecoder().decode(detail ?? '').trim() || message_of(error)
  return new Response(`${text}\n`, { status: 502, headers: TEXT_HEADERS })
}
