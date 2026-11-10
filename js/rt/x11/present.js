import { concat, i16, request, u32 } from './wire.js'

export const PRESENT_OPTION = Object.freeze({
  None: 0,
  Async: 1 << 0,
  Copy: 1 << 1,
  UST: 1 << 2,
  Suboptimal: 1 << 3,
  AsyncMayTear: 1 << 4,
})

export const PRESENT_EVENT_MASK = Object.freeze({
  ConfigureNotify: 1 << 0,
  CompleteNotify: 1 << 1,
  IdleNotify: 1 << 2,
  RedirectNotify: 1 << 3,
})

export const query_version = (major, client_major = 1, client_minor = 4) =>
  request(major, 0, concat([u32(client_major), u32(client_minor)]))

export const select_input = (major, { eid, window, mask }) =>
  request(major, 3, concat([u32(eid), u32(window), u32(mask)]))

// dominux's PRESENT 1.4 layout carries two CARD32 pad words after `serial`
// before x/y-off; its handler and tests both consume that shape, so match it.
// The idle fence is triggered by the server once it no longer samples the pixmap.
export const pixmap = (major, { window, pixmap, serial, options = 0, xOffset = 0, yOffset = 0, waitFence = 0, idleFence = 0 }) =>
  request(major, 1, concat([
    u32(window), u32(pixmap), u32(serial),
    u32(0), u32(0),
    i16(xOffset), i16(yOffset), u32(0),
    u32(waitFence), u32(idleFence), u32(options), u32(0),
    u32(0), u32(0), u32(0), u32(0), u32(0), u32(0),
  ]))
