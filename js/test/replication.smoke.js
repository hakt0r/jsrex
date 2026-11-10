import { test, assert } from 'test:runner'
import { cells, createReplicaReceiver, createReplicator } from '../rt/cells.js'


const tick = () => new Promise((resolve) => setTimeout(resolve, 10))

const fake_cell = (seq = 0) => ({
  seq,
  export(from) {
    const bytes = this.seq > from ? Uint8Array.of(this.seq) : new Uint8Array(0)
    return Promise.resolve({ bytes, fromSeq: from, seq: this.seq, cv: this.seq })
  },
})

await test('the replicator sends each segment at most once', async () => {
  const source = fake_cell(3)
  const sent = []
  const replicator = createReplicator({
    cell: source,
    from: 0,
    interval: 1000,
    send: async (bytes) => sent.push(bytes[0]),
  })

  assert.equal(await replicator.flush(3), 3)
  assert.deepEqual(sent, [3])
  assert.equal(replicator.cursor, 3)

  await replicator.flush(3)
  assert.deepEqual(sent, [3])

  source.seq = 5
  assert.equal(await replicator.flush(5), 5)
  assert.deepEqual(sent, [3, 5])
  replicator.close()
})

await test('flush resolves only after the transport acknowledges', async () => {
  const source = fake_cell(1)
  let release
  let done = false
  const replicator = createReplicator({
    cell: source,
    from: 0,
    interval: 1000,
    send: () => new Promise((resolve) => (release = resolve)),
  })

  const pending = replicator.flush(1).then(() => (done = true))
  await tick()
  assert.equal(done, false)

  release()
  await pending
  assert.equal(done, true)
  replicator.close()
})

await test('commit({ peer }) resolves after the peer acknowledges', async () => {
  globalThis.core = {
    op(name) {
      if (name === 'op_cell_open') return { handle: 1, seq: 0, cv: 0, epoch: 0 }
      if (name === 'op_cell_commit') return { seq: 1, cv: 1 }
      throw new Error(`unexpected op ${name}`)
    },
  }
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const source = fake_cell(1)
  const sent = []
  const peer = createReplicator({
    cell: source,
    from: 0,
    interval: 1000,
    send: async (bytes) => sent.push(bytes[0]),
  })

  const commit = await cell.commit({ peer })
  assert.equal(commit.seq, 1)
  assert.equal(cell.seq, 1)
  assert.deepEqual(sent, [1])
  peer.close()
})

await test('commit({ peer }) rejects when the transport fails', async () => {
  globalThis.core = {
    op(name) {
      if (name === 'op_cell_open') return { handle: 1, seq: 0, cv: 0, epoch: 0 }
      if (name === 'op_cell_commit') return { seq: 1, cv: 1 }
      throw new Error(`unexpected op ${name}`)
    },
  }
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const peer = createReplicator({
    cell: fake_cell(1),
    from: 0,
    interval: 1000,
    send: () => Promise.reject(new Error('send failed')),
  })

  await assert.rejects(cell.commit({ peer }), /send failed/)
  peer.close()
})

await test('the receiver applies the segment to the peer cell', async () => {
  const applied = []
  const receive = createReplicaReceiver({
    cell: {
      apply(segment) {
        applied.push(segment[0])
        return { seq: 1, cv: 1, applied: 1 }
      },
    },
  })

  const receipt = await receive(Uint8Array.of(9))
  assert.deepEqual(applied, [9])
  assert.equal(receipt.applied, 1)
})

globalThis.core = undefined
