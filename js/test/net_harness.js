// Shared mocked core bridge for the net smoke tests.
const ENTRY = 'file:///app/main.js'
const PONG = new TextEncoder().encode('pong')

export const net = {
  calls: [],
  nextWorkerId: 1,
  viewReleases: 0,
  eventQueue: [],
  streamWindow: 256 * 1024,
  streamQueued: 0,
  streamAccepted: 0,
  streamTerminal: false,
  streamCanceled: false,
  requestPullQueue: new Map(),
  requestCanceled: [],
}

const arenas = new Map()
let nextArena = 1
const fetchStreams = new Map()

const arenaChunk = (bytes) => {
  const arena = nextArena++
  arenas.set(arena, bytes)
  return { bodyRef: { arena, offset: 0, len: bytes.length } }
}

const drainStream = (bytes) => {
  net.streamQueued = Math.max(0, net.streamQueued - bytes)
}

function makeNetBlob(requests) {
  const enc = new TextEncoder()
  const heads = requests.map((r) => enc.encode(`${r.method} ${r.url} HTTP/1.1\r\nHost: x\r\n\r\n`))
  const count = requests.length
  const recSize = 48
  const recStart = 8
  let poolOff = recStart + count * recSize
  let total = poolOff
  for (const h of heads) total += h.length
  total = (total + 3) & ~3
  const buf = new Uint8Array(total)
  const u32 = new Uint32Array(buf.buffer)
  u32[0] = count
  let p = poolOff
  requests.forEach((_, i) => {
    const b = 2 + i * 12
    u32[b] = i + 1
    u32[b + 1] = 1
    u32[b + 2] = 0xffffffff
    u32[b + 3] = p
    u32[b + 4] = heads[i].length
    buf.set(heads[i], p)
    p += heads[i].length
  })
  return buf
}

globalThis.core = {
  op(name, ...args) {
    net.calls.push({ name, args })
    switch (name) {
      case 'op_net_serve':
        return { id: 42, port: args[0].port ?? 8080 }
      case 'op_net_fetch': {
        if (args[0].streamId != null) {
          const queue = fetchStreams.get(args[0].streamId)
          if (!queue) return { chunks: [{ body: PONG }], done: true }
          if (queue.length === 0) return { chunks: [], done: true }
          return { chunks: [queue.shift()], done: queue.length === 0 }
        }
        if (args[0].url.includes('/events')) {
          fetchStreams.set(2, net.eventQueue)
          return { streamId: 2, status: 200, statusText: 'OK', headers: [['content-type', 'text/event-stream']] }
        }
        return { streamId: 1, status: 200, statusText: 'OK', headers: [['content-type', 'text/plain']] }
      }
      case 'op_net_connections':
        return 2
      case 'op_net_sse_new':
        return 77
      case 'op_net_sse':
        return undefined
      case 'op_net_drain':
        return { connections: 4, sse: false, blob: makeNetBlob([{ method: 'GET', url: '/tick' }]) }
      case 'op_net_submit':
      case 'op_net_respond':
      case 'op_net_close':
      case 'op_net_handoff':
      case 'op_net_body_register':
        return undefined
      case 'op_net_stream_open':
        return 900
      case 'op_net_stream_credit':
        return Math.max(0, net.streamWindow - net.streamQueued)
      case 'op_net_stream_write': {
        const chunk = args[2]
        const done = args[3]
        const accepted = Math.min(Math.max(0, net.streamWindow - net.streamQueued), chunk.length)
        const terminal = done && accepted === chunk.length
        net.streamQueued += accepted
        net.streamAccepted += accepted
        if (terminal) net.streamTerminal = true
        return accepted
      }
      case 'op_net_stream_cancel':
        net.streamCanceled = true
        return undefined
      case 'op_net_request_pull': {
        const queue = net.requestPullQueue.get(args[1]) ?? []
        const chunks = queue.length > 0 ? [queue.shift()] : []
        return { chunks, done: queue.length === 0, cancelled: false }
      }
      case 'op_net_request_cancel':
        net.requestCanceled.push(args[1])
        return undefined
      case 'op_net_ws_events':
        return []
      case 'op_net_ws_upgrade':
      case 'op_net_ws_server_send':
      case 'op_net_ws_server_ping':
      case 'op_net_ws_server_close':
        return { ok: true }
      case 'op_worker_is_worker':
        return false
      case 'op_core_entry':
        return ENTRY
      case 'op_worker_spawn': {
        const id = net.nextWorkerId++
        return [id, net.nextWorkerId++, net.nextWorkerId++]
      }
      case 'op_sig_watch':
      case 'op_core_wake':
        return undefined
      case 'op_worker_terminate':
        return undefined
      case 'op_worker_shutdown':
        return Promise.resolve()
      default:
        throw new Error(`unexpected op ${name}`)
    }
  },
  view(ref) {
    const bytes = arenas.get(ref.arena)
    const view = bytes.subarray(ref.offset, ref.offset + ref.len)
    view.arena = ref.arena
    view.release = () => {
      net.viewReleases++
      arenas.delete(ref.arena)
    }
    return view
  },
  arena(id) {
    return arenas.get(id).buffer
  },
}

export { ENTRY, PONG, arenaChunk, drainStream, makeNetBlob }
