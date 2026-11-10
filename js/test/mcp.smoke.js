import { test, assert } from 'test:runner'
import {
  create_server,
  fail,
  from_error,
  INVALID_PARAMS,
  json,
  list_tools,
  ok,
  PARSE_ERROR,
  parse,
  text,
} from 'rt:mcp'

test('exports the wire helpers', () => {
  assert.deepEqual(parse('{"jsonrpc":"2.0","id":1,"method":"ping"}'), { jsonrpc: '2.0', id: 1, method: 'ping' })
  assert.equal(parse('not json'), null)
  assert.deepEqual(ok(1, { ok: true }), { jsonrpc: '2.0', id: 1, result: { ok: true } })
  assert.deepEqual(fail(1, INVALID_PARAMS, 'bad'), {
    jsonrpc: '2.0',
    id: 1,
    error: { code: INVALID_PARAMS, message: 'bad' },
  })
  assert.equal(PARSE_ERROR, -32700)
})

test('exports the result helpers', () => {
  assert.deepEqual(text('hello'), { content: [{ type: 'text', text: 'hello' }] })
  assert.deepEqual(json({ a: 1 }), { content: [{ type: 'text', text: '{\n  "a": 1\n}' }] })
  assert.deepEqual(from_error(new Error('nope')), {
    content: [{ type: 'text', text: 'nope' }],
    isError: true,
  })
})

test('exposes the tool list and server factory', () => {
  const tools = list_tools()
  assert.ok(Array.isArray(tools) && tools.length > 0)
  assert.ok(tools.every((tool) => typeof tool.schema?.name === 'string'))
  const server = create_server({ root: '/tmp', version: 'test' })
  assert.equal(typeof server.receive, 'function')
  assert.equal(typeof server.close, 'function')
  return server.close()
})
