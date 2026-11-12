const MAX_DESCRIPTION = 300

const description_of = (remote) => {
  const text = remote.description ?? remote.type ?? null
  if (typeof text !== 'string' || text.length <= MAX_DESCRIPTION) return text
  return text.slice(0, MAX_DESCRIPTION) + '…'
}

export const value_of = (remote) => {
  if (remote === undefined || remote === null) return null
  if ('value' in remote) return remote.value
  if (remote.unserializableValue !== undefined) return remote.unserializableValue
  return description_of(remote)
}

export const exception_text = (details) =>
  details.exception?.description ?? details.text ?? 'the expression threw'

export const frame_summary = (frame, index) => ({
  index,
  functionName: frame.functionName || '(anonymous)',
  url: frame.url || '',
  line: (frame.location?.lineNumber ?? 0) + 1,
  column: (frame.location?.columnNumber ?? 0) + 1,
  scriptId: frame.location?.scriptId ?? '',
  callFrameId: frame.callFrameId ?? '',
})

export const pause_summary = (session) => {
  if (session.paused === null) return { paused: false, running: session.exit === null }
  return {
    paused: true,
    reason: session.paused.reason ?? '',
    hitBreakpoints: session.paused.hitBreakpoints ?? [],
    frames: (session.paused.callFrames ?? []).map(frame_summary),
  }
}

export const session_summary = (session) => ({
  sessionId: session.id,
  pid: session.child.pid,
  wsUrl: session.url,
  running: session.exit === null && session.paused === null,
  paused: session.paused !== null,
  detached: session.detached === true,
  exit: session.exit,
  breakpoints: [...session.breakpoints.values()],
  scripts: session.scripts.size,
})

export const frame_of = (session, index = 0) => {
  const frames = session.paused?.callFrames ?? []
  const frame = frames[Number(index) || 0]
  if (frame === undefined) throw new Error('no paused frame at index ' + index)
  return frame
}

const normalize = (path) => {
  const out = []
  for (const part of path.split('/')) {
    if (part === '' || part === '.') continue
    if (part === '..') out.pop()
    else out.push(part)
  }
  return '/' + out.join('/')
}

export const resolve_url = (params, options) => {
  const raw = String(params.url ?? '')
  if (raw === '') return ''
  if (/^(file|https?):/.test(raw)) return raw
  const base = params.cwd ?? options.cwd
  return 'file://' + normalize(raw.startsWith('/') ? raw : base + '/' + raw)
}
