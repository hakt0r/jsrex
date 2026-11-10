// present-events — the reusable Present emitter must produce exactly the bytes
// the per-event writer did, and must keep each emitted packet independent.

import { test, assert } from 'test:runner'
import { writer } from 'rt:x11/server/protocol/writer.js'
import { EVENT } from 'rt:x11/server/protocol/opcodes.js'
import { PRESENT_EVENT, present_event_writer } from 'rt:x11/server/protocol/present.js'

const TWO32 = 0x100000000
const MAJOR = 131
const SEQUENCE = 9
const UST = 1234567890123
const MSC = 424242

const split = (value) => [value >>> 0, Math.floor(value / TWO32)]

const reference = (little, evtype, body) => {
  const w = writer({ little, size: 64 })
  w.u8(EVENT.GenericEvent).u8(MAJOR).u16(SEQUENCE)
  const length_at = w.length
  w.u32(0)
  w.u16(evtype)
  body(w)
  w.align()
  w.patch_u32(length_at, w.length / 4 - 8)
  return w.finish()
}

const same = (actual, expected, label) => {
  assert.equal(actual.length, expected.length, `${label} length`)
  for (let index = 0; index < expected.length; index++) {
    assert.equal(actual[index], expected[index], `${label} byte ${index}`)
  }
}

const complete_reference = (little, record) =>
  reference(little, PRESENT_EVENT.CompleteNotify, (w) => {
    const ust = split(record.ust)
    const msc = split(record.msc)
    w.u8(record.kind).u8(record.mode).u32(record.eid).u32(record.window).u32(record.serial)
    w.u32(ust[0]).u32(ust[1]).u32(msc[0]).u32(msc[1])
  })

const idle_reference = (little, record) =>
  reference(little, PRESENT_EVENT.IdleNotify, (w) => {
    w.pad(2).u32(record.eid).u32(record.window).u32(record.serial)
    w.u32(record.pixmap).u32(record.idleFence)
  })

const configure_reference = (little, record) =>
  reference(little, PRESENT_EVENT.ConfigureNotify, (w) => {
    w.pad(2).u32(record.eid).u32(record.window)
    w.i16(record.x).i16(record.y).u16(record.width).u16(record.height)
    w.i16(record.offX).i16(record.offY)
    w.u16(record.pixmapWidth).u16(record.pixmapHeight).u32(record.pixmapFlags)
  })

const COMPLETE = {
  eid: 0x4200, window: 0x4300, serial: 0x4400,
  kind: 1, mode: 2, ust: UST, msc: MSC,
}

const IDLE = {
  eid: 0x4200, window: 0x4300, serial: 0x4400, pixmap: 0x4500, idleFence: 0x4600,
}

const CONFIGURE = {
  eid: 0x4200, window: 0x4300, x: -17, y: 23, width: 1920, height: 1080,
  offX: -3, offY: 5, pixmapWidth: 1900, pixmapHeight: 1060, pixmapFlags: 1,
}

const emit_complete = (encoder, record) =>
  encoder.complete(MAJOR, SEQUENCE, record.eid, record.window, record.serial,
    record.kind, record.mode, record.ust, record.msc)

const emit_idle = (encoder, record) =>
  encoder.idle(MAJOR, SEQUENCE, record.eid, record.window, record.serial, record.pixmap, record.idleFence)

for (const little of [true, false]) {
  await test(`CompleteNotify bytes match the per-event writer (${little ? 'little' : 'big'} endian)`, () => {
    const encoder = present_event_writer({ little })
    same(emit_complete(encoder, COMPLETE), complete_reference(little, COMPLETE), 'complete')
  })

  await test(`IdleNotify bytes match the per-event writer (${little ? 'little' : 'big'} endian)`, () => {
    const encoder = present_event_writer({ little })
    same(emit_idle(encoder, IDLE), idle_reference(little, IDLE), 'idle')
  })

  await test(`ConfigureNotify matches the writer (${little ? 'little' : 'big'} endian)`, () => {
    const encoder = present_event_writer({ little })
    same(encoder.configure(MAJOR, SEQUENCE, CONFIGURE.eid, CONFIGURE), configure_reference(little, CONFIGURE), 'configure')
  })
}

await test('Present events keep their on-wire sizes', () => {
  const encoder = present_event_writer()
  assert.equal(emit_complete(encoder, COMPLETE).length, 40)
  assert.equal(emit_idle(encoder, IDLE).length, 32)
  assert.equal(encoder.configure(MAJOR, SEQUENCE, CONFIGURE.eid, CONFIGURE).length, 40)
})

await test('one encoder emits independent packets', () => {
  const encoder = present_event_writer()
  const first = emit_complete(encoder, COMPLETE)
  const first_copy = first.slice()
  emit_idle(encoder, IDLE)
  emit_complete(encoder, { ...COMPLETE, eid: 0x9999, serial: 0x8888 })
  same(first, first_copy, 'the earlier packet is unchanged')
})
