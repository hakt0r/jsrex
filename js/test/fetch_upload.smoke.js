// Smoke tests for streamed request-body upload registration ordering.
import { test, assert } from 'test:runner'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

const body = () =>
  new ReadableStream({
    start(controller) {
      controller.enqueue(encoder.encode('hello '))
      controller.enqueue(encoder.encode('world'))
      controller.close()
    },
  })

const emptyReply = {
  streamId: null,
  url: '',
  status: 0,
  statusText: '',
  headers: [],
  chunks: [],
  done: false,
}

const harness = (kind) => {
  const calls = []
  const pushes = []
  const registered = new Set()
  const requireRegistered = (id) => {
    if (!registered.has(id)) throw new Error(`${kind} fetch: unknown upload`)
  }
  globalThis.core = {
    op(name, ...args) {
      calls.push({ name, args })
      if (name === 'op_net_fetch_upload_register' || name === 'op_http_fetch_upload_register') {
        registered.add(args[0])
        return undefined
      }
      if (name === 'op_net_fetch_upload') {
        const [id, chunk, end] = args
        requireRegistered(id)
        pushes.push({ chunk, end })
        return undefined
      }
      if (name === 'op_http_fetch_upload') {
        const { id, chunk, end } = args[0]
        requireRegistered(id)
        pushes.push({ chunk, end })
        return Promise.resolve()
      }
      if (name === 'op_net_fetch_upload_cancel' || name === 'op_http_fetch_upload_cancel') {
        registered.delete(args[0])
        return undefined
      }
      if (name === 'op_net_fetch' || name === 'op_http_fetch') {
        const request = args[0]
        if (request.streamId != null) return emptyReply
        return {
          streamId: 7,
          url: request.url,
          status: 200,
          statusText: 'OK',
          headers: [['content-type', 'text/plain']],
          chunks: [],
          done: false,
        }
      }
      throw new Error(`unexpected op ${name}`)
    },
  }
  return { calls, pushes }
}

const assertUploadOrder = (calls, pushes, prefix) => {
  const names = calls.map((call) => call.name)
  const register = names.indexOf(`${prefix}_fetch_upload_register`)
  const start = names.indexOf(`${prefix}_fetch`)
  const firstPush = names.indexOf(`${prefix}_fetch_upload`)
  assert.ok(register !== -1, 'register op called')
  assert.ok(register < start, 'register runs synchronously before start')
  assert.ok(register < firstPush, 'register runs before the first push')
  assert.equal(pushes.map((push) => decoder.decode(push.chunk)).join(''), 'hello world')
  assert.equal(pushes.at(-1).end, true)
}

await test('rt:net registers the upload queue before the first chunk push', async () => {
  const { calls, pushes } = harness('net')
  const { fetch } = await import('../rt/net.js')
  const response = await fetch('http://upload.test/post', { method: 'POST', body: body() })
  assert.equal(response.status, 200)
  assertUploadOrder(calls, pushes, 'op_net')
})

await test('rt:http registers the upload queue before the first chunk push', async () => {
  const { calls, pushes } = harness('http')
  const { fetch } = await import('../rt/http.js')
  const response = await fetch('https://upload.test/post', { method: 'POST', body: body() })
  assert.equal(response.status, 200)
  assertUploadOrder(calls, pushes, 'op_http')
})
