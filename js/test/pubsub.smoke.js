// Smoke test for rt:pubsub: query/response, topic fan-out, subscription guards
// and socket lifecycle over a fake WebSocket.

import { test, assert } from 'test:runner'
import { createPubSub } from '../rt/pubsub.js'

const until = async (ready) => {
  const deadline = Date.now() + 2000
  while (!ready() && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 5))
  return ready()
}

const socketOf = () => {
  const pending = []
  const waiting = []
  const socket = {
    closed: false,
    incoming_subs: {},
    outbox: [],
    send(text) {
      socket.outbox.push(JSON.parse(text))
      return Promise.resolve({ ok: true })
    },
    frames() {
      const next = () => {
        const frame = pending.shift()
        if (frame !== undefined) return Promise.resolve({ value: frame, done: false })
        return new Promise((resolve) => waiting.push(resolve))
      }
      return {
        next,
        return: () => Promise.resolve({ value: undefined, done: true }),
        [Symbol.asyncIterator]() {
          return this
        },
      }
    },
    push(message) {
      const frame = { type: 'text', data: JSON.stringify(message) }
      const waiter = waiting.shift()
      if (waiter === undefined) pending.push(frame)
      else waiter({ value: frame, done: false })
    },
    end() {
      socket.closed = true
      for (const waiter of waiting.splice(0)) waiter({ value: undefined, done: true })
    },
  }
  return socket
}

const query = (id, method, params = {}) => JSON.stringify({ type: 'query', id, method, params })

test('topics fan out and hooks bracket the first and last subscriber', () => {
  const bus = createPubSub()
  const events = []
  const starts = []
  const stops = []
  bus.setTopicHooks({ start: (topic) => starts.push(topic), stop: (topic) => stops.push(topic) })

  const offOne = bus.subscribe('topic', (data) => events.push(data))
  const offTwo = bus.subscribe('topic', (data) => events.push(data))

  assert.deepEqual(starts, ['topic'], 'the first subscriber starts the topic')
  assert.equal(bus.subscriberCount('topic'), 2, 'both subscribers are counted')
  assert.equal(bus.publish('topic', { n: 1 }), 2, 'publish returns the fan-out width')
  assert.deepEqual(events, [{ n: 1 }, { n: 1 }], 'every subscriber receives the payload')

  offOne()
  assert.deepEqual(stops, [], 'the topic stays started while one subscriber remains')
  offTwo()
  assert.deepEqual(stops, ['topic'], 'the last subscriber stops the topic')
  assert.equal(bus.publish('topic', { n: 2 }), 0, 'publishing to nobody reaches zero')
})

test('queries answer, reject and report unknown methods', async () => {
  const bus = createPubSub()
  bus.register({
    add: ({ params }) => params.a + params.b,
    fail: () => {
      throw new Error('nope')
    },
  })
  const socket = socketOf()

  await bus.handle(socket, query('1', 'ping'))
  await bus.handle(socket, query('2', 'add', { a: 2, b: 3 }))
  await bus.handle(socket, query('3', 'fail'))
  await bus.handle(socket, query('4', 'missing'))
  await bus.handle(socket, 'not json')

  assert.deepEqual(socket.outbox, [
    { type: 'response', id: '1', result: { ok: true } },
    { type: 'response', id: '2', result: 5 },
    { type: 'response', id: '3', error: 'nope' },
    { type: 'response', id: '4', error: 'unknown method: missing' },
  ])
})

test('subscriptions are guarded, idempotent and delivered as sub:event', async () => {
  const bus = createPubSub()
  bus.setSubscriptionGuard(async (_socket, topic) => topic === 'allowed')
  const socket = socketOf()

  await bus.handle(socket, query('1', 'subscribe', { topic: 'denied' }))
  await bus.handle(socket, query('2', 'subscribe', { topic: 'allowed' }))
  await bus.handle(socket, query('3', 'subscribe', { topic: 'allowed' }))
  bus.publish('allowed', { n: 1 })
  await bus.handle(socket, query('4', 'unsubscribe', { topic: 'allowed' }))
  bus.publish('allowed', { n: 2 })

  assert.deepEqual(socket.outbox[0], { type: 'response', id: '1', error: 'forbidden topic' })
  assert.deepEqual(socket.outbox[1], { type: 'response', id: '2', result: { ok: true } })
  assert.deepEqual(socket.outbox[2], { type: 'response', id: '3', result: { ok: true } })
  assert.deepEqual(socket.outbox[3], { type: 'sub:event', topic: 'allowed', data: { n: 1 } })
  assert.deepEqual(socket.outbox[4], { type: 'response', id: '4', result: { ok: true } })
  assert.equal(socket.outbox.length, 5, 'the second publish is not delivered after unsubscribe')
  assert.equal(bus.subscriberCount('allowed'), 0, 'unsubscribe releases the topic')
})

test('a guard error is reported as the query error', async () => {
  const bus = createPubSub()
  bus.setSubscriptionGuard(() => {
    throw new Error('guard broke')
  })
  const socket = socketOf()

  await bus.handle(socket, query('1', 'subscribe', { topic: 'any' }))

  assert.deepEqual(socket.outbox, [{ type: 'response', id: '1', error: 'guard broke' }])
})

test('serveSocket greets, dispatches and releases subscriptions', async () => {
  const bus = createPubSub({ version: 7 })
  bus.register({ hi: () => 'there' })
  const socket = socketOf()
  const serving = bus.serveSocket(socket)

  await until(() => socket.outbox.length === 1)
  assert.deepEqual(socket.outbox[0], { type: 'hello', version: 7 }, 'the socket is greeted first')

  socket.push({ type: 'query', id: '1', method: 'subscribe', params: { topic: 'live' } })
  await until(() => socket.outbox.some((message) => message.id === '1'))
  assert.equal(bus.subscriberCount('live'), 1, 'the query registers its subscription')

  socket.push({ type: 'query', id: '2', method: 'hi' })
  await until(() => socket.outbox.some((message) => message.id === '2'))
  assert.equal(socket.outbox.find((message) => message.id === '2').result, 'there', 'the query is dispatched')

  socket.end()
  await serving
  assert.equal(bus.subscriberCount('live'), 0, 'closing the socket releases its subscriptions')
})
