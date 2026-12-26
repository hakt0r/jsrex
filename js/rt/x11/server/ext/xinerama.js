// Xinerama 1.1 — one head per active output, else the root screen.

import { XINERAMA } from 'rt:x11/server/protocol/xinerama.js'
import { active_outputs_of } from './randr-outputs.js'

const root_screen = (state) => ({
  x: 0,
  y: 0,
  width: state.screen.width,
  height: state.screen.height,
})

const screen_of_output = (state, output) => ({
  x: output.x ?? 0,
  y: output.y ?? 0,
  width: (output.width ?? 0) > 0 ? output.width : state.screen.width,
  height: (output.height ?? 0) > 0 ? output.height : state.screen.height,
})

const screens_of = (state) => {
  const active = active_outputs_of(state)
  if (active.length === 0) return [root_screen(state)]
  return active.map((output) => screen_of_output(state, output))
}

export const extension = {
  name: 'Xinerama',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XINERAMA.QueryVersion: return query_version(ctx, r)
      case XINERAMA.GetState: return get_state(ctx, r)
      case XINERAMA.GetScreenCount: return get_screen_count(ctx, r)
      case XINERAMA.GetScreenSize: return get_screen_size(ctx)
      case XINERAMA.IsActive: return ctx.reply(0, (w) => w.u32(1))
      case XINERAMA.QueryScreens: return query_screens(ctx)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u8()
  const client_minor = r.u8()
  const [major, minor] = ctx.extension.version
  const version = client_major === major
    ? [major, Math.min(client_minor, minor)]
    : (client_major < major ? [client_major, client_minor] : [major, minor])
  return ctx.reply(0, (w) => { w.u16(version[0]); w.u16(version[1]) })
}

const get_state = (ctx, r) =>
  ctx.reply(1, (w) => w.u32(r.u32()))

const get_screen_count = (ctx, r) => {
  const window = r.u32()
  const count = Math.min(255, screens_of(ctx.state).length)
  return ctx.reply(count, (w) => w.u32(window))
}

const get_screen_size = (ctx) =>
  ctx.reply(0, (w) => w.u32(ctx.state.screen.width).u32(ctx.state.screen.height))

const query_screens = (ctx) => {
  const screens = screens_of(ctx.state)
  return ctx.reply(0, (w) => {
    w.u32(screens.length).pad(20)
    for (const screen of screens) {
      w.i16(screen.x).i16(screen.y).u16(screen.width).u16(screen.height)
    }
  })
}
