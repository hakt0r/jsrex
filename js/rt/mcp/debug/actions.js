import { read_logs } from './logs.js'
import { wait_pause } from './sessions.js'
import {
  exception_text,
  frame_of,
  pause_summary,
  resolve_url,
  session_summary,
  value_of,
} from './format.js'
import { error, json, text } from '../result.js'

const CONTROL_TIMEOUT = 10_000
const SCOPE_TIMEOUT = 30_000
const SCOPE_LIMIT = 50
const NAMES_ONLY = new Set(['script', 'global'])
const the_error = (value) => value

const SCOPE_SUMMARY = `function (limit) {
  const names = Object.getOwnPropertyNames(this)
  const variables = names.slice(0, limit).map((name) => {
    const value = Object.getOwnPropertyDescriptor(this, name)?.value
    const kind = value === null ? 'null' : Array.isArray(value) ? 'Array(' + value.length + ')' : typeof value
    return { name, kind }
  })
  return { total: names.length, variables }
}`

const CONTROL = {
  continue: 'Debugger.resume',
  stepOver: 'Debugger.stepOver',
  stepInto: 'Debugger.stepInto',
  stepOut: 'Debugger.stepOut',
  pause: 'Debugger.pause',
}

const timeout = (params, fallback) =>
  Number.isFinite(params.timeoutMs) ? Math.max(1000, params.timeoutMs) : fallback

const session_of = (params, state) => state.sessions.get(params.sessionId ?? '')

const properties_of = (items) =>
  items
    .filter((item) => item.value !== undefined)
    .map((item) => ({ name: item.name, value: value_of(item.value) }))
    .sort((a, b) => a.name.localeCompare(b.name))

const scope_wanted = (params) =>
  typeof params.scope === 'string' && params.scope !== '' ? params.scope : null

const scope_limit = (params) =>
  Number.isFinite(params.limit) ? Math.max(1, Math.trunc(params.limit)) : SCOPE_LIMIT

const scripts_of = (session, filter) => {
  const needle = typeof filter === 'string' ? filter : ''
  return [...session.scripts.values()]
    .filter((script) => needle === '' || (script.url ?? '').includes(needle))
    .map((script) => ({
      scriptId: script.scriptId,
      url: script.url ?? '',
      startLine: (script.startLine ?? 0) + 1,
      endLine: (script.endLine ?? 0) + 1,
    }))
}

const summary_of = async (session, objectId, limit) => {
  const reply = await session.cdp.send(
    'Runtime.callFunctionOn',
    {
      objectId,
      functionDeclaration: SCOPE_SUMMARY,
      arguments: [{ value: limit }],
      returnByValue: true,
      silent: true,
    },
    SCOPE_TIMEOUT,
  )
  const summary = reply.result?.value ?? {}
  return { total: summary.total ?? 0, variables: summary.variables ?? [] }
}

const scopes_of = async (session, params) => {
  const frame = frame_of(session, params.frame ?? 0)
  const wanted = scope_wanted(params)
  const limit = scope_limit(params)
  const out = []
  for (const scope of frame.scopeChain ?? []) {
    if (wanted !== null && scope.type !== wanted) continue
    const objectId = scope.object?.objectId
    if (objectId === undefined) {
      out.push({ type: scope.type, name: scope.name ?? '', total: 0, variables: [] })
      continue
    }
    if (NAMES_ONLY.has(scope.type)) {
      const summary = await summary_of(session, objectId, limit)
      out.push({ type: scope.type, name: scope.name ?? '', ...summary })
      continue
    }
    const reply = await session.cdp.send('Runtime.getProperties', { objectId, ownProperties: true })
    const variables = properties_of(reply.result ?? [])
    out.push({
      type: scope.type,
      name: scope.name ?? '',
      total: variables.length,
      variables: variables.slice(0, limit),
    })
  }
  return out
}

const source_of = async (session, params) => {
  const scriptId = String(params.scriptId ?? '')
  if (scriptId === '') throw new Error('the source action needs a scriptId')
  const reply = await session.cdp.send('Debugger.getScriptSource', { scriptId })
  return text(reply.scriptSource ?? '')
}

export const start = async (params, state) => {
  const session = await state.sessions.start(params)
  return json({ ...session_summary(session), state: pause_summary(session) })
}

const set_breakpoint = async (session, params, state) => {
  const line = Number(params.line)
  if (!Number.isFinite(line) || line < 1) throw new Error('a breakpoint needs a 1-based line')
  const location = { lineNumber: Math.trunc(line) - 1 }
  if (Number.isFinite(params.column)) location.columnNumber = Math.max(0, Math.trunc(params.column) - 1)
  const condition = typeof params.condition === 'string' ? params.condition : undefined
  const scriptId = String(params.scriptId ?? '')
  const url = resolve_url(params, state.options)
  const reply =
    scriptId !== ''
      ? await session.cdp.send('Debugger.setBreakpoint', {
          location: { scriptId, ...location },
          condition,
        })
      : await session.cdp.send('Debugger.setBreakpointByUrl', { url, ...location, condition })
  const locations = reply.locations ?? (reply.actualLocation === undefined ? [] : [reply.actualLocation])
  const record = {
    breakpointId: reply.breakpointId,
    url: scriptId !== '' ? scriptId : url,
    line: Math.trunc(line),
    column: Number.isFinite(params.column) ? Math.trunc(params.column) : 1,
    condition: condition ?? null,
    locations,
    resolved: locations.length > 0,
  }
  session.breakpoints.set(record.breakpointId, record)
  return record
}

export const breakpoints = async (params, state) => {
  const session = session_of(params, state)
  const action = params.action ?? 'set'
  if (action === 'list') return json([...session.breakpoints.values()])
  if (action === 'remove') {
    const breakpointId = String(params.breakpointId ?? '')
    if (breakpointId === '') throw new Error('removing a breakpoint needs a breakpointId')
    await session.cdp.send('Debugger.removeBreakpoint', { breakpointId })
    session.breakpoints.delete(breakpointId)
    return json({ removed: breakpointId })
  }
  if (action !== 'set') throw new Error('unknown breakpoint action: ' + action)
  return json(await set_breakpoint(session, params, state))
}

export const control = async (params, state) => {
  const session = session_of(params, state)
  const method = CONTROL[params.action]
  if (method === undefined) throw new Error('unknown debug control action: ' + params.action)
  if (params.action === 'pause' && session.paused !== null) return json(pause_summary(session))
  if (params.action !== 'pause' && session.paused === null) throw new Error('the program is not paused')
  if (params.action !== 'pause') session.paused = null
  const wait = timeout(params, CONTROL_TIMEOUT)
  const sent = await session.cdp.send(method, {}, wait).catch(the_error)
  if (sent instanceof Error) return json({ ...session_summary(session), message: sent.message })
  const paused = await wait_pause(session, wait).catch(the_error)
  if (paused instanceof Error) return json({ ...session_summary(session), message: paused.message })
  return json(pause_summary(session))
}

export const inspect = async (params, state) => {
  const action = params.action ?? 'stack'
  if (action === 'sessions') return json(state.sessions.list().map(session_summary))
  const session = session_of(params, state)
  if (action === 'stack') return json(pause_summary(session))
  if (action === 'scripts') return json(scripts_of(session, params.filter))
  if (action === 'source') return source_of(session, params)
  if (action === 'scopes') return json(await scopes_of(session, params))
  if (action !== 'status') throw new Error('unknown inspect action: ' + action)
  return json({
    ...session_summary(session),
    state: pause_summary(session),
    output: await read_logs(session.logs),
  })
}

export const evaluate = async (params, state) => {
  const session = session_of(params, state)
  const expression = String(params.expression ?? '')
  if (expression.trim() === '') throw new Error('jsrex_debug_eval needs an expression')
  const options = { expression, returnByValue: true, awaitPromise: true, includeCommandLineAPI: true }
  const reply =
    session.paused === null
      ? await session.cdp.send('Runtime.evaluate', options)
      : await session.cdp.send('Debugger.evaluateOnCallFrame', {
          ...options,
          callFrameId: frame_of(session, params.frame ?? 0).callFrameId,
        })
  if (reply.exceptionDetails !== undefined) return error(exception_text(reply.exceptionDetails))
  return json(value_of(reply.result))
}

export const output = async (params, state) => {
  const session = session_of(params, state)
  const out = await read_logs(session.logs, params.clear === true)
  const stderr = out.stderr.trimEnd()
  const body = [out.stdout.trimEnd(), stderr === '' ? '' : '--- stderr ---\n' + stderr].filter(Boolean).join('\n')
  return text(body === '' ? '(no output)' : body)
}

export const stop = async (params, state) => {
  const id = String(params.sessionId ?? '')
  await state.sessions.stop(id)
  return text('stopped ' + id)
}
