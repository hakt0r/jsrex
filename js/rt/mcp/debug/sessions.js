import { Command } from '../../process.js'
import { connect } from './cdp.js'
import { create_logs, read_logs, remove_logs, wait_for_line } from './logs.js'

const START_TIMEOUT = 10_000
const START_ATTEMPTS = 3
const SETUP_TIMEOUT = 10_000
const KILL_TIMEOUT = 2_000
const noop = () => {}
const the_error = (error) => error
const DEBUGGER_URL = /Debugger listening on (ws:\/\/\S+)/
const SHELL = 'out=$1; err=$2; shift 2; exec "$@" >"$out" 2>"$err"'

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const timeout = (params, fallback) =>
  Number.isFinite(params.timeoutMs) ? Math.max(0, params.timeoutMs) : fallback

const spawn = (options, params, logs) => {
  const kind = params.breakOnStart === true ? '--inspect-brk=' : '--inspect='
  const debug = [kind + '127.0.0.1:0', 'run', String(params.entry)]
  if (Array.isArray(params.args)) debug.push(...params.args.map(String))
  const args = ['-c', SHELL, 'jsrex', logs.stdout, logs.stderr, options.bin, ...debug]
  return new Command('/bin/sh', {
    args,
    cwd: params.cwd ?? options.cwd,
    stdin: 'null',
    stdout: 'null',
    stderr: 'null',
  }).spawn()
}

export const exit_error = (session) =>
  new Error('the debugged process exited' + (session.exit ? ' (code ' + session.exit.code + ')' : ''))

const settle_exit = async (session) => {
  if (session.exit !== null) return
  await Promise.race([session.child.status.catch(the_error), sleep(500)])
}

export const wait_pause = async (session, timeoutMs) => {
  if (session.paused !== null) return session.paused
  if (session.exit !== null) throw exit_error(session)
  try {
    await session.cdp.pump(() => session.paused !== null || session.exit !== null, timeoutMs)
  } catch (error) {
    if (session.cdp.timed_out()) {
      session.detached = true
      throw new Error('timed out waiting for the debugger; the session detached')
    }
    await settle_exit(session)
    if (session.exit !== null) throw exit_error(session)
    throw error
  }
  if (session.paused !== null) return session.paused
  throw exit_error(session)
}

const wire = (session) => {
  session.cdp.on('Debugger.scriptParsed', (params) => session.scripts.set(params.scriptId, params))
  session.cdp.on('Debugger.paused', (params) => {
    session.paused = params
  })
  session.cdp.on('Debugger.resumed', () => {
    session.paused = null
  })
}

const prepare = async (session, params) => {
  if (params.breakOnStart === true) {
    await session.cdp.post('Debugger.enable')
    await session.cdp.post('Runtime.runIfWaitingForDebugger')
    await wait_pause(session, timeout(params, START_TIMEOUT))
    return
  }
  await session.cdp.send('Debugger.enable', {}, SETUP_TIMEOUT)
}

const with_output = async (error, session) => {
  const status = await Promise.race([session.child.status.catch(the_error), sleep(500)])
  const output = await read_logs(session.logs)
  const exit = status instanceof Error ? '' : 'exit ' + JSON.stringify(status)
  const detail = [
    output.stderr === '' ? '' : 'stderr:\n' + output.stderr,
    output.stdout === '' ? '' : 'stdout:\n' + output.stdout,
    exit,
    'logs: ' + session.logs.stderr,
  ]
    .filter(Boolean)
    .join('\n')
  await remove_logs(session.logs)
  return new Error(detail === '' ? error.message : error.message + '\n' + detail)
}

const close = async (session) => {
  await session.cdp?.close().catch(noop)
  if (session.exit === null) session.child.kill('SIGTERM')
  await Promise.race([session.child.status.catch(the_error), sleep(KILL_TIMEOUT)])
  await remove_logs(session.logs)
  return session.exit
}

let counter = 0

export const create_sessions = (options) => {
  const sessions = new Map()

  const start_once = async (params) => {
    const entry = String(params.entry ?? '')
    if (entry === '') throw new Error('jsrex_debug_start needs an entry module')
    const id = 'session-' + ++counter
    const logs = create_logs()
    const child = spawn(options, params, logs)
    const session = {
      id,
      child,
      logs,
      cdp: null,
      url: '',
      paused: null,
      exit: null,
      detached: false,
      scripts: new Map(),
      breakpoints: new Map(),
    }
    child.status.then((status) => {
      session.exit = status
    }).catch(noop)
    const match = await wait_for_line(logs.stderr, DEBUGGER_URL, timeout(params, START_TIMEOUT))
    if (match === null) {
      child.kill('SIGTERM')
      throw await with_output(new Error('the debugger never announced its endpoint'), session)
    }
    const cdp = await connect(match[1]).catch(the_error)
    if (cdp instanceof Error) {
      child.kill('SIGTERM')
      throw await with_output(cdp, session)
    }
    session.cdp = cdp
    session.url = match[1]
    wire(session)
    const ready = await prepare(session, params).catch(the_error)
    if (ready instanceof Error) {
      child.kill('SIGTERM')
      throw await with_output(ready, session)
    }
    sessions.set(id, session)
    return session
  }

  const start = async (params) => {
    let last = new Error('cannot start a debug session')
    for (let attempt = 0; attempt < START_ATTEMPTS; attempt++) {
      const outcome = await start_once(params).catch(the_error)
      if (!(outcome instanceof Error)) return outcome
      last = outcome
    }
    throw last
  }

  const get = (id) => {
    const session = sessions.get(id)
    if (session === undefined) throw new Error('unknown debug session: ' + id)
    return session
  }

  const stop = async (id) => {
    const session = get(id)
    sessions.delete(id)
    await close(session)
    return session
  }

  const close_all = async () => {
    for (const id of [...sessions.keys()]) await stop(id).catch(noop)
  }

  return { start, get, stop, close_all, list: () => [...sessions.values()] }
}
