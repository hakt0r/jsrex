// XC-MISC 1.1 — XID range and allocation queries.

import { XCMISC } from 'rt:x11/server/protocol/xcmisc.js'

export const extension = {
  name: 'XC-MISC',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XCMISC.GetVersion: return get_version(ctx)
      case XCMISC.GetXIDRange: return get_xid_range(ctx)
      case XCMISC.GetXIDList: return get_xid_list(ctx, r)
      default: return ctx.bad()
    }
  },
}

const get_version = (ctx) => {
  const [major, minor] = ctx.extension.version
  return ctx.reply(0, (w) => w.u16(major).u16(minor))
}

const available_ids = (client) => Math.max(0, client.mask - client.next + 1)

const get_xid_range = (ctx) => {
  const start = ctx.client.base | (ctx.client.next << ctx.client.shift)
  return ctx.reply(0, (w) => w.u32(start).u32(available_ids(ctx.client)))
}

const get_xid_list = (ctx, r) => {
  const requested = r.u32()
  const count = Math.min(requested, available_ids(ctx.client))
  const ids = []
  for (let i = 0; i < count; i++) ids.push(ctx.client.base | ((ctx.client.next + i) << ctx.client.shift))
  ctx.client.next += count
  return ctx.reply(0, (w) => {
    w.u32(count).pad(20)
    for (const id of ids) w.u32(id)
  })
}
