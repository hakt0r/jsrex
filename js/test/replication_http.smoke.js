import { test, assert } from 'test:runner'
import { httpReplicator, replicaHandler } from '../rt/cells.js'
import { Request } from '../rt/net/request.js'
import { Response } from '../rt/net/response.js'


const encoder = new TextEncoder()
const decoder = new TextDecoder()
const SEGMENT = 'SEG:'
const SNAPSHOT = 'SNAP:'

const encode = (kind, payload) => encoder.encode(kind + JSON.stringify(payload))

const decode = (bytes) => {
  const text = decoder.decode(bytes)
  if (text.startsWith(SNAPSHOT)) return { kind: 'snapshot', ...JSON.parse(text.slice(SNAPSHOT.length)) }
  if (text.startsWith(SEGMENT)) return { kind: 'segment', ...JSON.parse(text.slice(SEGMENT.length)) }
  throw new Error('rt-cells: malformed segment')
}

class MemoryCell {
  constructor() {
    this.seq = 0
    this.cv = 0
    this.epoch = 0
    this.floor = 0
    this.data = new Map()
    this.log = []
  }

  commit(ops) {
    this.seq += 1
    this.cv += 1
    for (const [key, value] of ops) {
      if (value === null) this.data.delete(key)
      else this.data.set(key, value)
    }
    this.log.push({ seq: this.seq, cv: this.cv, ops })
    return { seq: this.seq, cv: this.cv }
  }

  export(from) {
    if (from < this.floor) {
      return { bytes: new Uint8Array(0), fromSeq: from, seq: this.seq, cv: this.cv, count: 0, snapshotRequired: true }
    }
    const records = this.log.filter((record) => record.seq > from && record.seq <= this.seq)
    const bytes = encode(SEGMENT, { fromSeq: from, seq: this.seq, cv: this.cv, records })
    return { bytes, fromSeq: from, seq: this.seq, cv: this.cv, count: records.length, snapshotRequired: false }
  }

  exportSnapshot() {
    const bytes = encode(SNAPSHOT, {
      seq: this.seq,
      cv: this.cv,
      epoch: this.epoch,
      data: [...this.data.entries()],
    })
    return { bytes, seq: this.seq, cv: this.cv, epoch: this.epoch }
  }

  async apply(bytes) {
    const decoded = decode(bytes)
    if (decoded.kind === 'snapshot') return this.applySnapshot(bytes)
    let applied = 0
    for (const record of decoded.records) {
      if (record.seq <= this.seq) continue
      if (record.seq !== this.seq + 1) {
        throw new Error(`rt-cells: segment gap (local seq ${this.seq}, incoming seq ${record.seq})`)
      }
      for (const [key, value] of record.ops) {
        if (value === null) this.data.delete(key)
        else this.data.set(key, value)
      }
      this.seq = record.seq
      this.cv = record.cv
      applied += 1
    }
    this.log.push(...decoded.records)
    return { seq: this.seq, cv: this.cv, applied, epoch: this.epoch }
  }

  async applySnapshot(bytes) {
    const decoded = decode(bytes)
    if (decoded.seq < this.seq) throw new Error('rt-cells: stale snapshot')
    if (decoded.epoch < this.epoch) throw new Error('rt-cells: snapshot epoch below floor')
    this.seq = decoded.seq
    this.cv = decoded.cv
    this.epoch = decoded.epoch
    this.floor = decoded.seq
    this.data = new Map(decoded.data)
    this.log = []
    return { seq: this.seq, cv: this.cv, applied: 0, epoch: this.epoch }
  }
}

const install_transport = (handler, { failures = 0, status = 503 } = {}) => {
  const original = globalThis.fetch
  let attempts = 0
  globalThis.fetch = async (url, init) => {
    attempts += 1
    if (attempts <= failures) {
      if (status === 'network') throw new Error('network down')
      return new Response('busy', { status })
    }
    return handler(new Request(url, init))
  }
  return {
    attempts: () => attempts,
    restore: () => {
      globalThis.fetch = original
    },
  }
}

const stale_transport = (seq) => {
  const original = globalThis.fetch
  globalThis.fetch = async () => new Response(JSON.stringify({ seq, cv: seq, applied: 0 }), { status: 200 })
  return {
    restore: () => {
      globalThis.fetch = original
    },
  }
}

const late_source = () => {
  const source = new MemoryCell()
  source.data.set('kept', 'from-snapshot')
  source.seq = 5
  source.cv = 5
  source.floor = 5
  source.commit([['late', 'one']])
  source.commit([['later', 'two']])
  return source
}

await test('a late joiner receives a snapshot then resumes segments', async () => {
  const source = late_source()
  const target = new MemoryCell()
  const transport = install_transport(replicaHandler({ cell: target }))
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    from: 0,
    retry: { attempts: 4, baseMs: 1, maxMs: 4 },
  })

  assert.equal(await replicator.flush(7), 7)
  assert.equal(target.seq, 7)
  assert.equal(target.floor, 7)
  assert.equal(target.data.get('kept'), 'from-snapshot')
  assert.equal(target.data.get('late'), 'one')
  assert.equal(target.data.get('later'), 'two')

  source.commit([['after', 'three']])
  assert.equal(await replicator.flush(8), 8)
  assert.equal(target.seq, 8)
  assert.equal(target.data.get('after'), 'three')

  replicator.close()
  transport.restore()
})

await test('a transient 5xx is retried with backoff', async () => {
  const source = new MemoryCell()
  source.commit([['k', 'v']])
  const target = new MemoryCell()
  const transport = install_transport(replicaHandler({ cell: target }), { failures: 2 })
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    from: 0,
    retry: { attempts: 5, baseMs: 1, maxMs: 4 },
  })

  assert.equal(await replicator.flush(1), 1)
  assert.equal(transport.attempts(), 3)
  assert.equal(target.data.get('k'), 'v')

  replicator.close()
  transport.restore()
})

await test('a network failure is retried with backoff', async () => {
  const source = new MemoryCell()
  source.commit([['k', 'v']])
  const target = new MemoryCell()
  const transport = install_transport(replicaHandler({ cell: target }), { failures: 1, status: 'network' })
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    from: 0,
    retry: { attempts: 3, baseMs: 1, maxMs: 2 },
  })

  assert.equal(await replicator.flush(1), 1)
  assert.equal(transport.attempts(), 2)
  assert.equal(target.data.get('k'), 'v')

  replicator.close()
  transport.restore()
})

await test('a replica that is ahead is not acked', async () => {
  const source = new MemoryCell()
  source.commit([['k', 'v']])
  const transport = stale_transport(99)
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    from: 0,
    retry: { attempts: 1, baseMs: 1, maxMs: 1 },
  })

  await assert.rejects(replicator.flush(1), /is ahead/)
  assert.equal(replicator.cursor, 0)

  replicator.close()
  transport.restore()
})

await test('an exhausted peer send rejects the write but keeps the replicator alive', async () => {
  const source = new MemoryCell()
  source.commit([['k', 'v']])
  const target = new MemoryCell()
  const transport = install_transport(replicaHandler({ cell: target }), { failures: 1 })
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    from: 0,
    retry: { attempts: 1, baseMs: 1, maxMs: 1 },
  })

  await assert.rejects(replicator.flush(1), /503/)
  const deadline = Date.now() + 1_000
  while (replicator.cursor < 1 && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 10))
  assert.equal(replicator.cursor, 1)
  assert.equal(target.data.get('k'), 'v')

  replicator.close()
  transport.restore()
})

await test('a bad bearer token is rejected without touching the replica', async () => {
  const source = new MemoryCell()
  source.commit([['k', 'v']])
  const target = new MemoryCell()
  const transport = install_transport(replicaHandler({ cell: target, token: 'secret' }))
  const replicator = httpReplicator({
    cell: source,
    url: 'http://peer',
    token: 'wrong',
    from: 0,
    retry: { attempts: 2, baseMs: 1, maxMs: 2 },
  })

  await assert.rejects(replicator.flush(1), /401/)
  assert.equal(target.seq, 0)

  replicator.close()
  transport.restore()
})

await test('the handler rejects a gap with 409 and malformed input with 400', async () => {
  const target = new MemoryCell()
  const handler = replicaHandler({ cell: target })

  const gap = encode(SEGMENT, {
    fromSeq: 0,
    seq: 2,
    cv: 2,
    records: [{ seq: 2, cv: 2, ops: [['k', 'v']] }],
  })
  const gap_response = await handler(new Request('http://peer/_cells', { method: 'POST', body: gap }))
  assert.equal(gap_response.status, 409)
  assert.equal(target.seq, 0)

  const bad_response = await handler(
    new Request('http://peer/_cells', { method: 'POST', body: encoder.encode('nope') }),
  )
  assert.equal(bad_response.status, 400)
})

globalThis.core = undefined
