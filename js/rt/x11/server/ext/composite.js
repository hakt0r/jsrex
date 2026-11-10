// Composite 0.4 — redirection, backing pixmaps and overlay windows.

import { COMPOSITE, COMPOSITE_REDIRECT } from 'rt:x11/server/protocol/composite.js'
import { rect } from 'rt:x11/server/regions.js'

const BAD_ID_CHOICE = 14

export const extension = {
  name: 'Composite',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case COMPOSITE.QueryVersion: return query_version(ctx, r)
      case COMPOSITE.RedirectWindow: return redirect(ctx, r, COMPOSITE.RedirectWindow)
      case COMPOSITE.RedirectSubwindows: return redirect(ctx, r, COMPOSITE.RedirectSubwindows)
      case COMPOSITE.UnredirectWindow: return unredirect(ctx, r)
      case COMPOSITE.UnredirectSubwindows: return unredirect(ctx, r)
      case COMPOSITE.CreateRegionFromBorderClip: return create_border_clip(ctx, r)
      case COMPOSITE.NameWindowPixmap: return name_window_pixmap(ctx, r)
      case COMPOSITE.GetOverlayWindow: return ctx.reply(0, (w) => w.u32(ctx.state.screen.root))
      case COMPOSITE.ReleaseOverlayWindow: return release_overlay(ctx, r)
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

const redirect = (ctx, r, subwindows) => {
  const window = ctx.res(r.u32(), 'window')
  const update = r.u8()
  if (window !== null) {
    window.redirect = { automatic: update === COMPOSITE_REDIRECT.Automatic, client: ctx.client.id, subwindows: subwindows === COMPOSITE.RedirectSubwindows }
  }
  return null
}

const unredirect = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  if (window !== null) window.redirect = null
  return null
}

const create_border_clip = (ctx, r) => {
  const id = r.u32()
  const window = ctx.res(r.u32(), 'window')
  if (id === 0 || ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  const width = window?.width ?? 0
  const height = window?.height ?? 0
  ctx.state.resources.set(id, { type: 'region', id, owner: ctx.client.id, rectangles: [rect(0, 0, width, height)] })
  return null
}

const name_window_pixmap = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const pixmap = r.u32()
  if (window === null) return null
  if (pixmap === 0 || ctx.state.resources.has(pixmap)) return ctx.error(BAD_ID_CHOICE, pixmap)
  ctx.state.resources.set(pixmap, {
    type: 'pixmap',
    id: pixmap,
    owner: ctx.client.id,
    drawable: window.id,
    width: window.width,
    height: window.height,
    depth: window.depth,
  })
  window.backingPixmap = pixmap
  return null
}

const release_overlay = (ctx, r) => {
  r.u32()
  return null
}
