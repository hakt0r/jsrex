import { readFile } from '../io.js'
import { createSecrets } from '../secrets.js'

const STDIN = '/dev/stdin'
const the_error = (error) => error

const attempt = (fn) => Promise.resolve().then(fn).catch(the_error)

export const run = async (options, deps = {}) => {
  const out = deps.print ?? ((line) => console.log(line))
  const store = deps.secrets ?? createSecrets({ provider: options.provider })
  const context = { options, deps, out, store }
  if (options.verb === 'info') return info(context)
  if (options.verb === 'list') return list(context)
  if (options.verb === 'get') return get(context)
  if (options.verb === 'set') return set(context)
  if (options.verb === 'remove' || options.verb === 'rm') return remove(context)
  if (options.verb === 'migrate') return migrate(context)
  return fail(out, `unknown verb ${options.verb}`)
}

const info = async (context) => {
  const value = await attempt(() => context.store.info())
  if (value instanceof Error) return fail(context.out, value.message)
  if (context.options.json === true) return printed(context.out, value)
  context.out(`provider ${value.provider}`)
  context.out(`plugins  ${value.plugins.join(', ')}`)
  context.out(`count    ${value.count}`)
  context.out(`dir      ${value.dir}`)
  return { ok: true, ...value }
}

const list = async (context) => {
  const rows = await attempt(() => context.store.list({ decrypt: context.options.decrypt }))
  if (rows instanceof Error) return fail(context.out, rows.message)
  if (context.options.json === true) return printed(context.out, rows)
  for (const row of rows) context.out(`${row.name} ${row.value}`)
  return { ok: true, rows }
}

const get = async (context) => {
  const name = require_key(context)
  if (name instanceof Error) return fail(context.out, name.message)
  const value = await attempt(() => context.store.get(name))
  if (value instanceof Error) return fail(context.out, value.message)
  if (value == null) return fail(context.out, `no secret ${name}`)
  context.out(value)
  return { ok: true, name, value }
}

const set = async (context) => {
  const name = require_key(context)
  if (name instanceof Error) return fail(context.out, name.message)
  const value = await value_of(context).catch(the_error)
  if (value instanceof Error) return fail(context.out, value.message)
  const wrote = await attempt(() => context.store.set(name, value))
  if (wrote instanceof Error) return fail(context.out, wrote.message)
  return { ok: true, name }
}

const remove = async (context) => {
  const name = require_key(context)
  if (name instanceof Error) return fail(context.out, name.message)
  const removed = await attempt(() => context.store.remove(name))
  if (removed instanceof Error) return fail(context.out, removed.message)
  if (removed !== true) return fail(context.out, `no secret ${name}`)
  context.out(`removed ${name}`)
  return { ok: true, name }
}

const migrate = async (context) => {
  const target = require_key(context)
  if (target instanceof Error) return fail(context.out, target.message)
  const done = await attempt(() => context.store.migrate(target))
  if (done instanceof Error) return fail(context.out, done.message)
  context.out(`migrated secrets to ${target}`)
  return { ok: true, provider: target }
}

const require_key = (context) => {
  const key = typeof context.options.key === 'string' ? context.options.key.trim() : ''
  return key === '' ? new Error('a key is required') : key
}

const value_of = async (context) => {
  const value = context.options.value
  if (typeof value === 'string') {
    if (value !== '-') return value
    return read_stdin(context)
  }
  if (typeof context.options.file === 'string' && context.options.file !== '') {
    return read_source(context, context.options.file)
  }
  throw new Error('set needs <value>, `-` for stdin, or --file <path>')
}

const read_stdin = (context) => read_source(context, STDIN)

const read_source = (context, path) => {
  const read = context.deps.readFile ?? readFile
  return read(path, { encoding: 'utf8' }).then(trim_newline)
}

const trim_newline = (text) => text.replace(/\r?\n$/, '')

const printed = (out, value) => {
  out(JSON.stringify(value, null, 2))
  return { ok: true, value }
}

const fail = (out, error) => {
  out(`secrets: ${error}`)
  return { ok: false, error }
}

const options = globalThis.__jsrexSecrets
if (options) {
  const result = await run(options)
  if (!result.ok) throw new Error(result.error)
}
