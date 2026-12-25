// PRESENT 1.4 — pixmap presentation, MSC notifications and completion events.

import { PRESENT, PRESENT_CAPABILITY } from 'rt:x11/server/protocol/present.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'

const SERVER_MAJOR = 1
const SERVER_MINOR = 4
const TWO32 = 0x100000000
// PixmapSynced carries acquire_syncobj, release_syncobj and two CARD64 points.


const NO_PRESENT = Object.freeze({
  select_input: () => null,
  present: () => null,
  notify_msc: () => null,
})

const present_hooks = (state) => state.hooks.present ?? NO_PRESENT

export const extension = {
  name: 'PRESENT',
  aliases: ['Present'],
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case PRESENT.QueryVersion: return query_version(ctx, r)
      case PRESENT.Pixmap: return present_pixmap(ctx, r, false)
      case PRESENT.NotifyMSC: return notify_msc_request(ctx, r)
      case PRESENT.SelectInput: return select(ctx, r)
      case PRESENT.QueryCapabilities: return query_capabilities(ctx, r)
      case PRESENT.PixmapSynced: return present_pixmap(ctx, r, true)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const minor = client_major === SERVER_MAJOR ? Math.min(client_minor, SERVER_MINOR) : SERVER_MINOR
  return ctx.reply(0, (w) => { w.u32(SERVER_MAJOR); w.u32(minor) })
}

const query_capabilities = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => w.u32(PRESENT_CAPABILITY.Async | PRESENT_CAPABILITY.Fence))
}

const read_u64 = (r) => r.u32() + r.u32() * TWO32

const read_notifies = (r) => {
  const count = Math.floor(r.remaining / 8)
  const notifies = []
  for (let index = 0; index < count; index++) notifies.push({ window: r.u32(), serial: r.u32() })
  return notifies
}

const read_timing = (r) => ({ targetMsc: read_u64(r), divisor: read_u64(r), remainder: read_u64(r) })

const read_tail = (r) => {
  const options = r.u32()
  r.pad(4)
  return { options, ...read_timing(r), notifies: read_notifies(r) }
}

const read_synced = (r) => {
  r.skip(8)
  const xOffset = r.i16()
  const yOffset = r.i16()
  const targetCrtc = r.u32()
  const acquireSyncobj = r.u32()
  const releaseSyncobj = r.u32()
  const acquirePoint = read_u64(r)
  const releasePoint = read_u64(r)
  return {
    xOffset, yOffset, targetCrtc, acquireSyncobj, releaseSyncobj, acquirePoint, releasePoint,
    synced: true, waitFence: 0, idleFence: 0, ...read_tail(r),
  }
}

const read_plain = (r) => {
  r.skip(8)
  const xOffset = r.i16()
  const yOffset = r.i16()
  const targetCrtc = r.u32()
  const waitFence = r.u32()
  const idleFence = r.u32()
  return { xOffset, yOffset, targetCrtc, waitFence, idleFence, ...read_tail(r) }
}

const validate = (ctx, window, pixmap) => {
  const window_record = ctx.res(window, 'window')
  if (window_record === null) return ctx.error(ERROR.Window, window)
  const pixmap_record = ctx.res(pixmap, 'pixmap')
  if (pixmap_record === null) return ctx.error(ERROR.Pixmap, pixmap)
  if (pixmap_record.depth !== window_record.depth) return ctx.error(ERROR.Match, 0)
  return null
}

const present_pixmap = (ctx, r, synced) => {
  const window = r.u32()
  const pixmap = r.u32()
  const serial = r.u32()
  const timing = synced ? read_synced(r) : read_plain(r)
  const failure = validate(ctx, window, pixmap)
  if (failure !== null) return failure
  if (synced === true) return ctx.error(ERROR.Value, 0)
  return present_hooks(ctx.state).present(ctx.state, {
    window,
    pixmap,
    serial,
    waitFence: timing.waitFence ?? 0,
    idleFence: timing.idleFence,
    ...timing,
  })
}

const notify_msc_request = (ctx, r) => {
  const window = r.u32()
  const serial = r.u32()
  r.pad(4)
  const targetMsc = read_u64(r)
  const divisor = read_u64(r)
  const remainder = read_u64(r)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  return present_hooks(ctx.state).notify_msc(ctx.state, window, { serial, targetMsc, divisor, remainder })
}

const select = (ctx, r) => {
  const eid = r.u32()
  const window = r.u32()
  const mask = r.u32()
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  const failure = present_hooks(ctx.state).select_input(ctx.state, ctx.client, eid, window, mask)
  return failure === null ? null : ctx.error(failure, eid)
}
