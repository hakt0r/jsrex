import { Command } from '../process.js'
import { serve } from '../std.js'
import { Response } from '../net/response.js'
import { callback_url, parse_callback, state_of } from './login-callback.js'
import { authorized_page } from './login-page.js'

const DEFAULT_HOST = 'containers.hazel.example'
const DEFAULT_ENGINE = 'podman'
const DEFAULT_TIMEOUT = 300
const LOOPBACK = '127.0.0.1'
const BROWSERS = ['xdg-open', 'open', 'sensible-browser']
const TIMED_OUT = { ok: false, reason: 'timeout' }
const NOT_FOUND = 'not found\n'
const BAD_REQUEST = 'bad request\n'

const the_error = (error) => error

export const run = async (options, deps = {}) => {
  const host = options.host ?? DEFAULT_HOST
  const engine = options.engine ?? DEFAULT_ENGINE
  const seconds = options.timeout ?? DEFAULT_TIMEOUT
  const state = state_of()
  const pending = Promise.withResolvers()
  const context = { state, pending, host, engine, printed: options.print === true }
  const server = serve({ host: LOOPBACK, port: 0 }, handler_for(context))
  const url = callback_url(host, server.port, state)
  console.log(url)
  if (should_open(options)) await open_browser(deps.launch ?? launch_browser, url)
  const limit = deadline(seconds)
  const result = await Promise.race([pending.promise, limit.promise]).finally(() => {
    limit.cancel()
    server.close()
  })
  if (!result.ok) throw new Error(`login: no approval within ${seconds}s`)
  if (options.print === true) return console.log(result.token)
  await engine_login(engine, host, result)
}

const handler_for = (context) => (request) => {
  if (request.method !== 'GET') return new Response(NOT_FOUND, { status: 404 })
  const parsed = parse_callback(request.url, context.state)
  if (!parsed.ok) return new Response(BAD_REQUEST, { status: 400 })
  context.pending.resolve(parsed)
  const body = authorized_page({
    host: context.host,
    user: parsed.user,
    engine: context.engine,
    printed: context.printed,
  })
  return new Response(body, {
    status: 200,
    headers: { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' },
  })
}

const should_open = (options) => options.open !== false && options.print !== true

const deadline = (seconds) => {
  const limit = Promise.withResolvers()
  const timer = setTimeout(() => limit.resolve(TIMED_OUT), seconds * 1_000)
  return { promise: limit.promise, cancel: () => clearTimeout(timer) }
}

const launch_browser = async (url) => {
  for (const browser of BROWSERS) {
    const command = new Command(browser, { args: [url], stdin: 'null', stdout: 'null', stderr: 'null' })
    const result = await command.status().catch(the_error)
    if (!(result instanceof Error) && result.success) return true
  }
  return false
}

const open_browser = async (launch, url) => launch(url).catch(the_error)

const engine_login = async (engine, host, session) => {
  const child = new Command(engine, {
    args: ['login', '--username', session.user, '--password-stdin', host],
    stdin: 'piped',
    stdout: 'inherit',
    stderr: 'inherit',
  }).spawn()
  await child.stdin.end(session.token)
  const status = await child.status
  if (!status.success) throw new Error(`login: ${engine} exited with code ${status.code}`)
}

const options = globalThis.__jsrexLogin
if (options) await run(options)
