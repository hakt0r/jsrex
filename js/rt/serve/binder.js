// The compile binder. A compiled program is its own gateway, so after the
// entry's top level settles the engine calls `bindEntry` with the entry
// namespace: a program that already serves is left alone, and one that only
// exports `fetch` (or a `create` factory) gets a listener on the address its
// own configuration names. Only `jsrex compile` arms this; `jsrex run` and
// `jsrex deploy` never load this module.

import { appSection } from '../std.js'
import { native } from '../net/bridge.js'

const DEFAULT_HOST = '127.0.0.1'
const DEFAULT_PORT = 8787
const READY = 'jsrex: listening on '

const is_handler = (value) => typeof value === 'function'

const is_plain = (value) => value != null && (value.constructor === Object || value.constructor == null)

const serves = (value) => is_handler(value) || (is_plain(value) && is_handler(value.handle))

const kind_of = (value) => (value === undefined ? 'undefined' : value === null ? 'null' : typeof value)

const failure = (reason) => ({ ok: false, reason })

const settled = async (task) => {
  try {
    return { ok: true, value: await task }
  } catch (error) {
    return failure(error?.stack ?? error?.message ?? String(error))
  }
}

const config_of = async (name) => {
  if (!name) return {}
  const section = await settled(appSection(name))
  return section.ok ? section.value : {}
}

/** A compiled bundle is named after its executable. */
const app_name = async () => {
  const program = await settled(Promise.resolve().then(() => native('op_core_program')))
  return program.ok ? String(program.value ?? '') : ''
}

const address = (config) => {
  const raw = config.port ?? DEFAULT_PORT
  const port = Number(raw)
  if (!Number.isInteger(port) || port < 0 || port > 65535) return failure(`the program's port is not a number: ${raw}`)
  return { ok: true, host: String(config.host ?? DEFAULT_HOST), port }
}

const pending = (namespace, read, name) => {
  const where = () => read().then(address)
  const create = namespace.create
  if (is_handler(create)) return { build: async () => create(await read()), where: where() }
  if (is_handler(namespace.fetch)) return { build: async () => namespace.fetch, where: where() }
  return failure(
    `the entry exports \`${kind_of(namespace.fetch)}\` as \`fetch\` and \`${kind_of(namespace.create)}\` as \`create\`; ` +
      'a compiled program needs `fetch(request) -> Response` or `create(options) -> app`, or it may call `serve` itself',
  )
}

/** A compiled CLI exports neither handler; it is not a web app, so the binder leaves it alone. */
const is_handler_entry = (namespace) => is_handler(namespace.fetch) || is_handler(namespace.create)

const open = async () => {
  const net = await settled(import('rt:net'))
  if (net.ok === false) return failure(`rt:net does not load: ${net.reason}`)
  const { serve, servers } = net.value
  if (!(servers instanceof Map)) return failure('rt:net did not export `servers`')
  if (!is_handler(serve)) return failure('rt:net did not export `serve`')
  if (servers.size > 0) return { adopted: [...servers.values()][0] }
  return { serve, servers }
}

const announce = (where, port) => {
  console.log(`${READY}http://${where.host}:${port}`)
  return { ok: true, host: where.host, port }
}

/**
 * Bind the compiled entry on the address its configuration names. Returns
 * `{ ok, host, port }` or the reason it could not bind; it never throws, so the
 * engine reports one honest failure and exits non-zero.
 */
export const bindEntry = async (namespace) => {
  if (!is_handler_entry(namespace)) return { ok: true, host: null, port: 0 }
  const net = await open()
  if (net.ok === false) return net
  if (net.adopted) return { ok: true, host: null, port: net.adopted.port ?? 0 }
  const name = await app_name()
  const app = pending(namespace, () => config_of(name), name)
  if (app.ok === false) return app
  const where = await app.where
  if (where.ok === false) return where
  const built = await settled(app.build())
  if (built.ok === false) return failure(`create() failed: ${built.reason}`)
  if (!serves(built.value)) return failure(`create() returned \`${kind_of(built.value)}\`, not a request handler`)
  const server = await settled(Promise.resolve().then(() => net.serve(where, built.value)))
  if (server.ok === false) return failure(`serve(${where.host}:${where.port}) failed: ${server.reason}`)
  return announce(where, server.value.port ?? where.port)
}
