// DAMAGE 1.1 — damage objects and the Notify event flush.

import { DAMAGE } from 'rt:x11/server/protocol/damage.js'
import { writer } from 'rt:x11/server/protocol/writer.js'
import { extents } from 'rt:x11/server/regions.js'
import { create_damage, destroy_damage, add_damage, subtract_damage } from 'rt:x11/server/damage.js'
import { deliver_to_client } from 'rt:x11/server/events.js'

const BAD_ID_CHOICE = 14
const BAD_DRAWABLE = 9
const BAD_DAMAGE = 0

export const extension = {
  name: 'DAMAGE',
  handle(ctx) {
    ctx.state.damageFlush = flush
    const r = ctx.req.r
    switch (ctx.req.data) {
      case DAMAGE.QueryVersion: return query_version(ctx, r)
      case DAMAGE.Create: return create(ctx, r)
      case DAMAGE.Destroy: return destroy(ctx, r)
      case DAMAGE.Subtract: return subtract(ctx, r)
      case DAMAGE.Add: return add(ctx, r)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const [major, minor] = ctx.extension.version
  const version = client_major === major ? [major, Math.min(client_minor, minor)] : (client_major < major ? [client_major, client_minor] : [major, minor])
  return ctx.reply(0, (w) => { w.u32(version[0]); w.u32(version[1]) })
}

const create = (ctx, r) => {
  const id = r.u32()
  const drawable = r.u32()
  const level = r.u8()
  if (ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(BAD_DRAWABLE, drawable)
  const record = create_damage(ctx.state, ctx.client, id, drawable)
  record.level = level
  return null
}

const destroy = (ctx, r) => {
  const id = r.u32()
  if (ctx.res(id, 'damage') === null) return ctx.error(BAD_DAMAGE, id)
  destroy_damage(ctx.state, id)
  return null
}

const damage_of = (ctx, id) => ctx.res(id, 'damage')

const subtract = (ctx, r) => {
  const id = r.u32()
  const repair = r.u32()
  const parts = r.u32()
  const record = damage_of(ctx, id)
  if (record === null) return ctx.error(BAD_DAMAGE, id)
  const region = ctx.res(repair, 'region') ?? ctx.res(parts, 'region')
  subtract_damage(record, region?.rectangles ?? [...record.rects])
  return null
}

const add = (ctx, r) => {
  const id = r.u32()
  const repair = r.u32()
  const parts = r.u32()
  const record = damage_of(ctx, id)
  if (record === null) return ctx.error(BAD_DAMAGE, id)
  const region = ctx.res(repair, 'region') ?? ctx.res(parts, 'region')
  for (const box of region?.rectangles ?? []) add_damage(record, box)
  return null
}

const geometry_of = (state, record) => {
  const drawable = state.resources.get(record.drawable)
  if (drawable === undefined) return record.rects[0] ?? { x: 0, y: 0, width: 0, height: 0 }
  return { x: drawable.x ?? 0, y: drawable.y ?? 0, width: drawable.width ?? 0, height: drawable.height ?? 0 }
}

const send_notify = (state, entry, record, box, geometry) => {
  const client = state.clients.find((candidate) => candidate.id === record.owner)
  if (client === undefined || client.closed) return
  const w = writer({ little: client.little, size: 32 })
  w.u8(entry.firstEvent).u8(record.level === 1 ? 3 : 2).u16(client.sequence & 0xffff)
  w.u32(record.drawable).u32(record.id).u32(state.time)
  w.i16(box.x).i16(box.y).u16(box.width).u16(box.height)
  w.i16(geometry.x).i16(geometry.y).u16(geometry.width).u16(geometry.height)
  deliver_to_client(client, w.finish())
}

const flush = (state) => {
  const entry = state.byName?.get('DAMAGE')
  if (entry === undefined) return
  for (const record of state.damage.values()) {
    if (record.rects.length === 0) continue
    const box = extents(record.rects)
    if (box === null) continue
    send_notify(state, entry, record, box, geometry_of(state, record))
    record.rects = []
  }
}
