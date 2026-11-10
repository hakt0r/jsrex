import { Command } from '../process.js'
import { Response } from '../net/response.js'

import { cgiEnv, head_end, parse_head } from './cgi-shared.js'

const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }
const MAX_HEAD = 64 * 1024
const MAX_STDERR = 8 * 1024
const decoder = new TextDecoder()
const BODYLESS = new Set(['GET', 'HEAD'])

const the_error = (error) => error
const noop = () => {}
const as_empty = () => ''
const message_of = (error) => (error instanceof Error ? error.message : String(error))
const release = (chunk) => {
  if (chunk && typeof chunk.release === 'function') chunk.release()
}

const stop = (child) => {
  try {
    Promise.resolve(child.kill()).catch(noop)
  } catch (error) {
    noop()
  }
}

export function cgiHandler(options) {
  const { binary, args = [], cwd, env = {}, before } = options
  if (typeof binary !== 'string' || binary.length === 0) throw new TypeError('cgiHandler: binary is required')
  return (request) => handle(request, { binary, args, cwd, env, before })
}

async function handle(request, options) {
  const url = new URL(request.url, 'http://cgi.local')
  const env = { ...cgiEnv(request, url), ...options.env }
  if (options.before) {
    const early = await Promise.resolve()
      .then(() => options.before({ request, env, url }))
      .catch(the_error)
    if (early instanceof Response) return early
    if (early instanceof Error) return failure(early)
  }
  return execute(request, env, options)
}

function execute(request, env, options) {
  let child
  try {
    child = new Command(options.binary, {
      args: options.args,
      cwd: options.cwd,
      env,
      stdin: 'piped',
      stdout: 'piped',
      stderr: 'piped',
    }).spawn()
  } catch (error) {
    return failure(error)
  }
  const stderr = collect_stderr(child)
  pump_body(request, child).catch(noop)
  return reply(request, child, stderr)
}

async function pump_body(request, child) {
  if (!child.stdin) return
  if (BODYLESS.has(request.method) || !request.body) return child.stdin.end()
  for await (const chunk of request.body) await child.stdin.write(chunk)
  return child.stdin.end()
}

async function collect_stderr(child) {
  if (!child.stderr) return ''
  let output = ''
  for await (const chunk of child.stderr) {
    output += decoder.decode(chunk)
    release(chunk)
    if (output.length > MAX_STDERR) output = output.slice(-MAX_STDERR)
  }
  return output
}

async function reply(request, child, stderr) {
  const iterator = child.stdout[Symbol.asyncIterator]()
  const head = await read_head(iterator)
  if (head instanceof Error) {
    stop(child)
    return failure(head, await stderr.catch(as_empty))
  }
  if (request.method === 'HEAD') {
    drain(iterator).catch(noop)
    return new Response(null, { status: head.status, headers: head.headers })
  }
  stderr.then((text) => {
    if (text.trim()) console.error('cgi:', text.trim())
  }, noop)
  const body = new globalThis.ReadableStream(
    {
      start: (controller) => {
        if (head.rest.length > 0) controller.enqueue(head.rest)
      },
      pull: (controller) =>
        iterator.next().then(
          (step) => {
            if (step.done) return controller.close()
            controller.enqueue(new Uint8Array(step.value))
            release(step.value)
          },
          (error) => controller.error(error),
        ),
      cancel: () => stop(child),
    },
    { highWaterMark: 0 },
  )
  return new Response(body, { status: head.status, headers: head.headers })
}

async function read_head(iterator) {
  let buffer = new Uint8Array(0)
  for (;;) {
    const step = await iterator.next().catch(the_error)
    if (step instanceof Error) return step
    if (step.done) return new Error('cgi: exited before response headers')
    buffer = concat(buffer, new Uint8Array(step.value))
    release(step.value)
    const end = head_end(buffer)
    if (end !== null) {
      const { headers, status } = parse_head(buffer.subarray(0, end.index))
      return { headers, status, rest: buffer.slice(end.index + end.length) }
    }
    if (buffer.length > MAX_HEAD) return new Error('cgi: response headers too large')
  }
}

async function drain(iterator) {
  for (;;) {
    const step = await iterator.next()
    if (step.done) return
    release(step.value)
  }
}

function concat(left, right) {
  if (left.length === 0) return right
  const out = new Uint8Array(left.length + right.length)
  out.set(left)
  out.set(right, left.length)
  return out
}

function failure(error, detail = '') {
  const text = String(detail ?? '').trim() || message_of(error)
  return new Response(`${text}\n`, { status: 502, headers: TEXT_HEADERS })
}
