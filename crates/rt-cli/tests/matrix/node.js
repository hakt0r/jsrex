import { env } from 'rt:io'
import { cells, httpReplicator, replicaHandler } from 'rt:cells'
import { serve, Response } from 'rt:net'

const PORT = Number(env('PORT') ?? 0)
const PEER_URLS = (env('PEER_URLS') ?? env('PEER_URL') ?? '')
  .split(',')
  .map((url) => url.trim())
  .filter(Boolean)
const PEER_URL = PEER_URLS[0] ?? ''
const ROLE = env('ROLE') ?? 'owner'
const OWNER = env('OWNER') ?? 'matrix'
const TOKEN = env('TOKEN') || null
const TTL = Number(env('TTL') ?? 800)
const CLASS = env('CELL_CLASS') ?? 'matrix'
const ID = env('CELL_ID') ?? 'one'
const ENGINE = env('ENGINE') ?? 'kv'
const RENEW_MS = Math.max(50, Math.floor(TTL / 3))
const RETRY = { attempts: 3, baseMs: 20, maxMs: 50 }

const MIGRATIONS = [{ version: 1, sql: 'create table if not exists items (id text primary key not null, body text)' }]
const UPSERT = 'insert into items (id, body) values (?, ?) on conflict(id) do update set body = excluded.body'

const decoder = new TextDecoder()
const the_error = (error) => error
const noop = () => {}

const cell = await cells.open({
  class: CLASS,
  id: ID,
  fenced: true,
  engine: ENGINE,
  migrations: ENGINE === 'sql' ? MIGRATIONS : [],
})
const receive = replicaHandler({ cell, token: TOKEN })

let lease = null
let replicators = PEER_URLS.map((url) =>
  httpReplicator({ cell, url, token: TOKEN, from: 0, retry: RETRY })
)

if (ROLE === 'owner') lease = await cell.lease({ owner: OWNER, ttl: TTL })

function renew_once() {
  const current = lease
  if (current === null) return
  cell.renew(current).then((next) => {
    if (lease === current) lease = next
  }, noop)
}

setInterval(renew_once, RENEW_MS)

async function health() {
  const current = await cell.owner().catch(() => null)
  const quarantined = await cell.quarantined().catch(() => null)
  return {
    role: ROLE,
    seq: cell.seq,
    cv: cell.cv.value,
    epoch: cell.epoch,
    owner: current ? current.owner : null,
    mine: current ? current.owner === OWNER : false,
    quarantined,
  }
}

async function state() {
  return { seq: cell.seq, cv: cell.cv.value, epoch: cell.epoch }
}

const as_text = (bytes) => (bytes ? decoder.decode(bytes) : null)
const flush_peers = (seq) => Promise.all(replicators.map((peer) => peer.flush(seq)))

async function write_kv(key, value, peer = true) {
  await cell.put(key, value)
  const commit = await cell.commit({})
  if (peer && replicators.length > 0) await flush_peers(commit.seq)
  return commit
}

async function write_sql(key, value, peer = true) {
  const commit = await cell.batch([{ sql: UPSERT, params: [key, value] }], {})
  if (peer && replicators.length > 0) await flush_peers(commit.seq)
  return commit
}

const write = (key, value, peer) => (ENGINE === 'sql' ? write_sql(key, value, peer) : write_kv(key, value, peer))

async function read(url) {
  const key = url.searchParams.get('key') ?? ''
  if (ENGINE !== 'sql') return { value: as_text(await cell.get(key)) }
  const rows = await cell.query('select body from items where id = ?', [key])
  return { value: rows.rows[0]?.[0] ?? null }
}

async function schema() {
  if (ENGINE !== 'sql') return { version: 0 }
  const rows = await cell.query('pragma user_version')
  return { version: Number(rows.rows[0]?.[0] ?? 0) }
}

async function promote() {
  const next = await cell.lease({ owner: `${OWNER}-promote-${Date.now()}`, ttl: TTL })
  lease = next
  return { epoch: next.epoch }
}

async function resync() {
  for (const peer of replicators) peer.close()
  replicators = []
  const snapshot = await fetch(`${PEER_URL}/_snapshot`)
  if (!snapshot.ok) return Response.json({ error: `peer snapshot ${snapshot.status}` }, { status: 502 })
  const bytes = await snapshot.bytes()
  await cell.quarantine(cell.seq)
  const applied = await cell.applySnapshot(bytes)
  replicators = PEER_URLS.map((url) =>
    httpReplicator({ cell, url, token: TOKEN, from: applied.seq, retry: RETRY })
  )
  return Response.json({ seq: applied.seq, cv: applied.cv, epoch: applied.epoch })
}

const resync_route = () =>
  resync().catch((error) => Response.json({ error: error.message }, { status: 500 }))

async function write_route(url) {
  if (lease === null) return Response.json({ error: 'not owner' }, { status: 409 })
  const key = url.searchParams.get('key') ?? ''
  const value = url.searchParams.get('value') ?? ''
  const peer = url.searchParams.get('peer') !== '0'
  const commit = await write(key, value, peer).catch(the_error)
  if (commit instanceof Error) return Response.json({ error: commit.message, seq: cell.seq }, { status: 503 })
  return Response.json({ seq: commit.seq, cv: commit.cv })
}

async function snapshot_route() {
  await cell.snapshot()
  return Response.json({ seq: cell.seq, cv: cell.cv.value })
}

async function snapshot_export() {
  const exported = await cell.exportSnapshot()
  return new Response(exported.bytes, { headers: { 'content-type': 'application/x-jsrex-segment' } })
}

async function promote_route() {
  const promoted = await promote().catch(the_error)
  if (promoted instanceof Error) return Response.json({ error: promoted.message }, { status: 409 })
  return Response.json(promoted)
}

async function handle(request) {
  const url = new URL(request.url, 'http://matrix.local')
  const path = url.pathname
  if (request.method === 'GET' && path === '/health') return Response.json(await health())
  if (request.method === 'GET' && path === '/state') return Response.json(await state())
  if (request.method === 'GET' && path === '/schema') return Response.json(await schema())
  if (request.method === 'GET' && path === '/read') return Response.json(await read(url))
  if (request.method === 'GET' && path === '/_snapshot') return snapshot_export()
  if (request.method === 'POST' && path === '/write') return write_route(url)
  if (request.method === 'POST' && path === '/promote') return promote_route()
  if (request.method === 'POST' && path === '/snapshot') return snapshot_route()
  if (request.method === 'POST' && path === '/resync') return resync_route()
  if (request.method === 'POST' && path === '/_cells') return receive(request)
  return Response.json({ error: 'not found' }, { status: 404 })
}

const server = serve({ host: '127.0.0.1', port: PORT }, handle)
console.log(`ready ${server.port}`)
