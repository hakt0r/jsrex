import { create_sessions } from './debug/sessions.js'
import { list_docs, read_doc, SCHEME } from './docs.js'
import { error as error_result } from './result.js'
import { write } from './stdio.js'
import { list_tools } from './tools.js'
import {
  fail,
  INVALID_PARAMS,
  INVALID_REQUEST,
  METHOD_NOT_FOUND,
  ok,
  PARSE_ERROR,
  parse,
} from './wire.js'

const VERSIONS = ['2025-06-18', '2025-03-26', '2024-11-05']
const LATEST = VERSIONS[0]
const INTERNAL_ERROR = -32603
const the_error = (value) => value
const as_empty_list = () => []

const INSTRUCTIONS = [
  'jsrex is a reactive JavaScript runtime. Prefer these tools over guessing:',
  'jsrex_docs for API pages, jsrex_eval/jsrex_run for one-shots, jsrex_test for suites.',
  'To debug: jsrex_debug_start (breakOnStart to pause before the entry), set 1-based',
  'breakpoints with jsrex_debug_breakpoints, advance with jsrex_debug_control, then read',
  'the stack and scopes with jsrex_debug_inspect and evaluate in a frame with',
  'jsrex_debug_eval. jsrex_debug_output streams the process output; stop with',
  'jsrex_debug_stop. jsrex_mcp_reload relaunches this server over the same stdio',
  'pipes (after editing js/rt/mcp) without an editor restart.',
].join(' ')

const version_of = (requested) => (VERSIONS.includes(requested) ? requested : LATEST)

const initialize = (message, state) =>
  ok(message.id, {
    protocolVersion: version_of(message.params?.protocolVersion),
    capabilities: { tools: {}, resources: {} },
    serverInfo: { name: 'jsrex', version: state.options.version },
    instructions: INSTRUCTIONS,
  })

const call_tool = async (message, state) => {
  const params = message.params ?? {}
  const tool = state.tools.find((entry) => entry.schema.name === params.name)
  if (tool === undefined) return fail(message.id, INVALID_PARAMS, 'unknown tool: ' + params.name)
  const outcome = await tool.run(params.arguments ?? {}, state).catch(the_error)
  if (outcome instanceof Error) return ok(message.id, error_result(outcome.message))
  return ok(message.id, outcome)
}

const list_resources = async (message, state) => {
  const resources = await list_docs(state.options).catch(as_empty_list)
  return ok(message.id, { resources })
}

const read_resource = async (message, state) => {
  const uri = String(message.params?.uri ?? '')
  if (!uri.startsWith(SCHEME)) return fail(message.id, INVALID_PARAMS, 'unknown resource: ' + uri)
  const content = await read_doc(state.options, uri.slice(SCHEME.length)).catch(the_error)
  if (content instanceof Error) return fail(message.id, INVALID_PARAMS, content.message)
  return ok(message.id, { contents: [{ uri, mimeType: 'text/markdown', text: content }] })
}

const methods = (state) => ({
  initialize: (message) => initialize(message, state),
  'notifications/initialized': () => null,
  'notifications/cancelled': () => null,
  ping: (message) => ok(message.id, {}),
  'tools/list': (message) => ok(message.id, { tools: state.tools.map((tool) => tool.schema) }),
  'tools/call': (message) => call_tool(message, state),
  'resources/list': (message) => list_resources(message, state),
  'resources/read': (message) => read_resource(message, state),
  'prompts/list': (message) => ok(message.id, { prompts: [] }),
})

const dispatch = (message, handlers) => {
  if (message === null || message.jsonrpc !== '2.0' || typeof message.method !== 'string') {
    const invalid = message !== null && message.id !== undefined
    return Promise.resolve(invalid ? fail(message.id, INVALID_REQUEST, 'invalid request') : null)
  }
  const handler = handlers[message.method]
  if (handler === undefined) {
    return Promise.resolve(message.id === undefined ? null : fail(message.id, METHOD_NOT_FOUND, 'unknown method: ' + message.method))
  }
  return Promise.resolve().then(() => handler(message))
}

export const create_server = (options, hooks = {}) => {
  const state = { options, hooks, sessions: create_sessions(options), tools: list_tools() }
  const handlers = methods(state)
  return {
    receive: async (line) => {
      if (line.trim() === '') return
      const message = parse(line)
      if (message === null) return write(fail(null, PARSE_ERROR, 'invalid JSON'))
      const reply = await dispatch(message, handlers).catch(the_error)
      if (reply instanceof Error) return write(fail(message.id ?? null, INTERNAL_ERROR, reply.message))
      if (reply !== null) write(reply)
    },
    close: () => state.sessions.close_all(),
  }
}
