// PRESENT 1.4 minor opcodes, event kinds, options and completion modes.

import { fixed_writer } from './writer.js'
import { EVENT } from './opcodes.js'

export const PRESENT = Object.freeze({
  QueryVersion: 0,
  Pixmap: 1,
  NotifyMSC: 2,
  SelectInput: 3,
  QueryCapabilities: 4,
  PixmapSynced: 5,
})

export const PRESENT_EVENT = Object.freeze({
  ConfigureNotify: 0,
  CompleteNotify: 1,
  IdleNotify: 2,
  RedirectNotify: 3,
})

export const PRESENT_EVENT_MASK = Object.freeze({
  ConfigureNotify: 1 << 0,
  CompleteNotify: 1 << 1,
  IdleNotify: 1 << 2,
  RedirectNotify: 1 << 3,
})

export const PRESENT_OPTION = Object.freeze({
  None: 0,
  Async: 1 << 0,
  Copy: 1 << 1,
  UST: 1 << 2,
  Suboptimal: 1 << 3,
  AsyncMayTear: 1 << 4,
})

export const PRESENT_CAPABILITY = Object.freeze({
  None: 0,
  Async: 1,
  Fence: 2,
  UST: 4,
  AsyncMayTear: 8,
  Syncobj: 16,
})

export const PRESENT_COMPLETE_KIND = Object.freeze({
  Pixmap: 0,
  NotifyMSC: 1,
})

export const PRESENT_COMPLETE_MODE = Object.freeze({
  Copy: 0,
  Flip: 1,
  Skip: 2,
  SuboptimalCopy: 3,
})

const EVENT_BYTES = 64
const TWO32 = 0x100000000

const begin = (w, major, sequence, evtype) => {
  w.reset()
  w.u8(EVENT.GenericEvent).u8(major).u16(sequence)
  w.u32(0)
  return w.u16(evtype)
}

const finish = (w) => {
  w.align()
  w.patch_u32(4, w.length / 4 - 8)
  return w.finish()
}

const low = (value) => value >>> 0
const high = (value) => Math.floor(value / TWO32)

/**
 * A Present event emitter over one fixed buffer. Present emits several events
 * per frame and each is at most 40 bytes, so a per-event writer would put a
 * buffer, a DataView and ~20 closures on the GC every time. One emitter lives
 * per client; each emitted packet is a fresh copy for the output queue.
 */
export const present_event_writer = ({ little = true } = {}) => {
  const w = fixed_writer({ little, size: EVENT_BYTES })
  return {
    complete(major, sequence, eid, window, serial, kind, mode, ust, msc) {
      begin(w, major, sequence, PRESENT_EVENT.CompleteNotify)
      w.u8(kind).u8(mode).u32(eid).u32(window).u32(serial)
      w.u32(low(ust)).u32(high(ust)).u32(low(msc)).u32(high(msc))
      return finish(w)
    },
    idle(major, sequence, eid, window, serial, pixmap, idle_fence) {
      begin(w, major, sequence, PRESENT_EVENT.IdleNotify)
      w.pad(2).u32(eid).u32(window).u32(serial)
      w.u32(pixmap).u32(idle_fence)
      return finish(w)
    },
    configure(major, sequence, eid, record) {
      begin(w, major, sequence, PRESENT_EVENT.ConfigureNotify)
      w.pad(2).u32(eid).u32(record.window)
      w.i16(record.x).i16(record.y).u16(record.width).u16(record.height)
      w.i16(record.offX).i16(record.offY)
      w.u16(record.pixmapWidth).u16(record.pixmapHeight).u32(record.pixmapFlags)
      return finish(w)
    },
  }
}
