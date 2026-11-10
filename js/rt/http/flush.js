// rt:http flush — run one tick's dispatch for every live HTTPS server.

import { coreBridge, OPS } from './bridge.js'
import { __dispatch, expireSlots, trackSlot } from './dispatch.js'
import { servers } from './servers.js'
import { deliverFrames, flushUpgrades } from './socket.js'
import { flushRequestStreams, flushResponseBodies, flushStreams, releaseRequestBodyStream } from '../net/body.js'

// A descriptor with status 0 tells the native side the handler for this slot has
// not settled yet: keep its request queued in place. Emitting one item per
// outstanding slot every tick lets a later response be submitted while an
// earlier async handler (e.g. a slow proxy fetch) is still in flight; a ready
// prefix only would stall every response until the slowest one finished.
const DEFERRED = { status: 0 }

// Wire format shared with `rt-core`'s op_http_respond: u32 count, then one
// entry per slot, in dispatch order. A deferred slot is one KIND_DEFERRED byte;
// a response is u8 kind, u16 status, u8 flags, u32 sseCell, u32 stream, then
// length-prefixed headers/body/file bytes, then an optional (arena, offset,
// len) bodyRef.
const KIND_DEFERRED = 0
const KIND_RESPONSE = 1
const KIND_ABSENT = 2

const FLAG_SSE = 1
const FLAG_BODY_REF = 2
const FLAG_SSE_CELL = 4
const FLAG_STREAM = 8

// Reused across ticks: every array is fully consumed before the next tick.
const descriptors = []
const upgrades = []
const tunnels = []
const answered = []

const encoder = new globalThis.TextEncoder()
let batch = new Uint8Array(4096)
let batchView = new DataView(batch.buffer)
let batchLen = 0

const drainReady = (entry, descriptors, upgrades, tunnels, answered) => {
  const outstanding = entry.outstanding
  if (outstanding.length === 0) return
  const keep = []
  let blocked = null
  for (const slot of outstanding) {
    if (!slot.ready) {
      descriptors.push(DEFERRED)
      keep.push(slot)
      // HTTP/1.1 responses on one connection must stay in request order. HTTP/2
      // streams are independent, so a slow stream never blocks its siblings.
      if (!slot.h2) (blocked ??= new Set()).add(slot.conn)
      continue
    }
    if (slot.upgrade) {
      upgrades.push(slot.upgrade)
      continue
    }
    if (slot.tunnel) {
      tunnels.push(slot.tunnel)
      continue
    }
    if (!slot.h2 && blocked?.has(slot.conn)) {
      descriptors.push(DEFERRED)
      keep.push(slot)
      continue
    }
    descriptors.push(slot.descriptor)
    if (slot.stream) answered.push(slot.stream)
  }
  entry.outstanding = keep
}

/**
 * rt-core integration seam: start one tick's handlers for every live HTTPS
 * server and service any request-body reads they asked for. The loop glue calls
 * this inside the tick's first `batch()`, then gives the executor one microtask
 * turn before `flushHttpRespond`, so a handler that settled without a new kernel
 * event answers in this same tick instead of the next one.
 */
export function flushHttpDispatch() {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return
  for (const [id, entry] of servers) {
    let used = core.op(OPS.dispatch, id, entry.dispatchBuffer)
    if (used < 0) {
      entry.dispatchBuffer = new Uint8Array(-used)
      used = core.op(OPS.dispatch, id, entry.dispatchBuffer)
    }
    if (used < 0) throw new Error('rt:http: dispatch buffer did not fit after growing')
    const { slots } = __dispatch(id, entry.dispatchBuffer)
    for (const slot of slots) {
      trackSlot(slot, id)
      entry.outstanding.push(slot)
    }
    flushRequestStreams(id, 'http')
  }
}

export function flushHttpRespond() {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return
  flushResponseBodies()
  for (const [id, entry] of servers) {
    descriptors.length = 0
    upgrades.length = 0
    tunnels.length = 0
    answered.length = 0
    expireSlots(entry, id)
    drainReady(entry, descriptors, upgrades, tunnels, answered)
    // Upgrades answer themselves and are dropped from the native pending queue,
    // so they are submitted before the positional response batch.
    flushUpgrades(core, id, upgrades)
    flushTunnels(core, id, tunnels)
    deliverFrames(core, id, entry)
    if (descriptors.length > 0) core.op(OPS.respond, id, encodeBatch(descriptors))
    for (const stream of answered) releaseRequestBodyStream('http', id, stream)
    flushStreams(id, 'http')
  }
}

const encodeBatch = (items) => {
  batchLen = 0
  putU32(items.length)
  for (const item of items) encodeDescriptor(item)
  return batch.subarray(0, batchLen)
}

const encodeDescriptor = (descriptor) => {
  if (descriptor == null) return putU8(KIND_ABSENT)
  if (descriptor.status === 0) return putU8(KIND_DEFERRED)
  putU8(KIND_RESPONSE)
  putU16(descriptor.status)
  const flags = (descriptor.sse ? FLAG_SSE : 0) |
    (descriptor.bodyRef ? FLAG_BODY_REF : 0) |
    (descriptor.sseCell != null ? FLAG_SSE_CELL : 0) |
    (descriptor.stream != null ? FLAG_STREAM : 0)
  putU8(flags)
  putU32(descriptor.sseCell ?? 0)
  putU32(descriptor.stream ?? 0)
  putText(descriptor.headers ?? '')
  const body = descriptor.body ?? null
  putU32(body === null ? 0 : body.length)
  if (body !== null && body.length !== 0) putBytes(body)
  putText(descriptor.bodyFile ?? null)
  if (descriptor.bodyRef) {
    putU32(descriptor.bodyRef.arena)
    putU32(descriptor.bodyRef.offset)
    putU32(descriptor.bodyRef.len)
  }
}

const putU8 = (value) => {
  ensure(1)
  batch[batchLen++] = value
}

const putU16 = (value) => {
  ensure(2)
  batchView.setUint16(batchLen, value, true)
  batchLen += 2
}

const putU32 = (value) => {
  ensure(4)
  batchView.setUint32(batchLen, value, true)
  batchLen += 4
}

const putBytes = (bytes) => {
  ensure(bytes.length)
  batch.set(bytes, batchLen)
  batchLen += bytes.length
}

const putText = (text) => {
  const lengthAt = batchLen
  putU32(0)
  if (text == null || text.length === 0) return
  ensure(text.length * 3)
  const { written } = encoder.encodeInto(text, batch.subarray(batchLen))
  batchLen += written
  batchView.setUint32(lengthAt, written, true)
}

const ensure = (need) => {
  if (batchLen + need <= batch.length) return
  let size = batch.length * 2
  while (size < batchLen + need) size *= 2
  const grown = new Uint8Array(size)
  grown.set(batch.subarray(0, batchLen))
  batch = grown
  batchView = new DataView(batch.buffer)
}

const flushTunnels = (core, id, tunnels) => {
  for (const item of tunnels) core.op(OPS.tunnel, id, item.conn, item.target)
}
