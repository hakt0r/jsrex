// X-Resource 1.2 — per-client resource accounting.

import { XRES } from 'rt:x11/server/protocol/xres.js'

const BPP = 4

export const extension = {
  name: 'X-Resource',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XRES.QueryVersion: return query_version(ctx, r)
      case XRES.QueryClients: return query_clients(ctx)
      case XRES.QueryClientResources: return query_client_resources(ctx, r)
      case XRES.QueryClientPixmapBytes: return query_client_pixmap_bytes(ctx, r)
      case XRES.QueryClientIds: return query_client_ids(ctx, r)
      case XRES.QueryResourceBytes: return query_resource_bytes(ctx, r)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u8()
  const client_minor = r.u8()
  const [major, minor] = ctx.extension.version
  const version = client_major === major ? [major, Math.min(client_minor, minor)] : (client_major < major ? [client_major, client_minor] : [major, minor])
  return ctx.reply(0, (w) => { w.u16(version[0]); w.u16(version[1]) })
}

const query_clients = (ctx) => {
  const clients = ctx.state.clients
  return ctx.reply(0, (w) => {
    w.u32(clients.length).pad(20)
    for (const client of clients) w.u32(client.base).u32(client.mask)
  })
}

const owned = (ctx, clientId) =>
  [...ctx.state.resources.values()].filter((record) => record.owner === clientId)

const query_client_resources = (ctx, r) => {
  const clientId = r.u32()
  const counts = new Map()
  for (const record of owned(ctx, clientId)) counts.set(record.type, (counts.get(record.type) ?? 0) + 1)
  const entries = [...counts.entries()].sort((left, right) => left[0].localeCompare(right[0]))
  return ctx.reply(0, (w) => {
    w.u32(entries.length).pad(20)
    for (const [type, count] of entries) w.u32(ctx.atom(type)).u32(count)
  })
}

const query_client_pixmap_bytes = (ctx, r) => {
  const clientId = r.u32()
  const bytes = owned(ctx, clientId)
    .filter((record) => record.type === 'pixmap')
    .reduce((sum, record) => sum + Math.floor((record.width ?? 0) * (record.height ?? 0) * BPP), 0)
  return ctx.reply(0, (w) => w.u32(bytes >>> 0).u32(Math.floor(bytes / 4294967296)))
}

const query_client_ids = (ctx, r) => {
  const specs = r.u32()
  for (let i = 0; i < specs; i++) {
    r.u32()
    r.u32()
  }
  return ctx.reply(0, (w) => w.u32(0))
}

const query_resource_bytes = (ctx, r) => {
  r.u32()
  const specs = r.u32()
  for (let i = 0; i < specs; i++) {
    r.u32()
    r.u32()
  }
  return ctx.reply(0, (w) => w.u32(0))
}
