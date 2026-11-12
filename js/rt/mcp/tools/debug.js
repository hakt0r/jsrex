import * as actions from '../debug/actions.js'

const sessionId = { type: 'string', description: 'session id returned by jsrex_debug_start' }
const frame = { type: 'number', description: 'paused call-frame index (0 is the innermost frame)' }
const action = (values, description) => ({ type: 'string', enum: values, description })

const schema = (name, description, properties, required = []) => ({
  name,
  description,
  inputSchema: { type: 'object', properties, required, additionalProperties: false },
})

export const debug_tools = [
  {
    schema: schema(
      'jsrex_debug_start',
      'Start a module under the V8 inspector and attach a CDP session. Use breakOnStart to pause before the entry module.',
      {
        entry: { type: 'string', description: 'entry module path' },
        args: { type: 'array', items: { type: 'string' }, description: 'arguments after the entry' },
        cwd: { type: 'string', description: 'working directory (default: the server cwd)' },
        breakOnStart: { type: 'boolean', description: 'pause before the entry module runs' },
        timeoutMs: { type: 'number', description: 'how long to wait for the inspector, in milliseconds' },
      },
      ['entry'],
    ),
    run: actions.start,
  },
  {
    schema: schema(
      'jsrex_debug_breakpoints',
      'Set, remove, or list breakpoints on a live debug session. Lines and columns are 1-based.',
      {
        sessionId,
        action: action(['set', 'remove', 'list'], 'defaults to set'),
        url: { type: 'string', description: 'script URL or file path (relative to cwd)' },
        scriptId: { type: 'string', description: 'use a scriptId instead of a URL' },
        line: { type: 'number', description: '1-based line' },
        column: { type: 'number', description: '1-based column' },
        condition: { type: 'string', description: 'only pause when this expression is truthy' },
        breakpointId: { type: 'string', description: 'the breakpoint to remove' },
      },
      ['sessionId'],
    ),
    run: actions.breakpoints,
  },
  {
    schema: schema(
      'jsrex_debug_control',
      'Resume, pause, or step a live debug session. Returns the new paused state, or the exit status when the program finishes.',
      {
        sessionId,
        action: action(['continue', 'stepOver', 'stepInto', 'stepOut', 'pause'], 'what to do next'),
        timeoutMs: { type: 'number', description: 'how long to wait for the next pause' },
      },
      ['sessionId', 'action'],
    ),
    run: actions.control,
  },
  {
    schema: schema(
      'jsrex_debug_inspect',
      'Read paused state: the stack, scope variables, parsed scripts, source, session status, or every session.',
      {
        sessionId,
        action: action(['stack', 'scopes', 'scripts', 'source', 'status', 'sessions'], 'defaults to stack'),
        frame,
        scriptId: { type: 'string', description: 'script to read for the source action' },
        filter: { type: 'string', description: 'substring filter for script URLs' },
        scope: { type: 'string', description: 'only this scope type (local, closure, module, script, global)' },
        limit: { type: 'number', description: 'max variables per scope (default 50)' },
      },
    ),
    run: actions.inspect,
  },
  {
    schema: schema(
      'jsrex_debug_eval',
      'Evaluate an expression in the running program: in the selected paused frame, or in the global context when running.',
      {
        sessionId,
        expression: { type: 'string', description: 'JavaScript expression' },
        frame,
      },
      ['sessionId', 'expression'],
    ),
    run: actions.evaluate,
  },
  {
    schema: schema(
      'jsrex_debug_output',
      'Read the debugged process stdout and stderr; clear the buffers when you have consumed them.',
      {
        sessionId,
        clear: { type: 'boolean', description: 'drop the captured lines after reading' },
      },
      ['sessionId'],
    ),
    run: actions.output,
  },
  {
    schema: schema('jsrex_debug_stop', 'Detach and terminate a debug session.', { sessionId }, ['sessionId']),
    run: actions.stop,
  },
]
