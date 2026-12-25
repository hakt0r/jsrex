// XTEST 2.2 — synthetic pointer and keyboard input.

import { XTEST } from 'rt:x11/server/protocol/xtest.js'

const NO_INPUT = Object.freeze({ motion: () => null, button: () => null, key: () => null })

const input_hooks = (state) => state.hooks.ext?.input ?? NO_INPUT

export const extension = {
  name: 'XTEST',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XTEST.GetVersion: return get_version(ctx)
      case XTEST.CompareCursor: return compare_cursor(ctx, r)
      case XTEST.FakeInput: return fake_input(ctx, r)
      case XTEST.GrabControl: return grab_control(ctx, r)
      default: return ctx.bad()
    }
  },
}

const get_version = (ctx) => {
  const [major, minor] = ctx.extension.version
  return ctx.reply(0, (w) => w.u16(major).u16(minor))
}

const compare_cursor = (ctx, r) => {
  r.u32()
  r.u32()
  return ctx.reply(0)
}

const is_pressed = (state, number) => (state.input.pointer.buttons & (1 << (number - 1))) === 0

const fake_input = (ctx, r) => {
  const type = r.u8()
  const detail = r.u8()
  r.skip(2)
  const time = r.u32()
  const root = r.u32()
  r.skip(8)
  const rootX = r.i16()
  const rootY = r.i16()
  r.skip(8)
  if (time !== 0) ctx.state.time = time
  const input = input_hooks(ctx.state)
  if (type === 6 && detail === 1) {
    const pointer = ctx.state.input.pointer
    input.motion(ctx.state, pointer.x + rootX, pointer.y + rootY)
  } else if (type === 0 || type === 6) input.motion(ctx.state, rootX, rootY)
  else if (type === 1) input.button(ctx.state, detail, is_pressed(ctx.state, detail))
  else if (type === 4) input.button(ctx.state, detail, true)
  else if (type === 5) input.button(ctx.state, detail, false)
  else if (type === 2) input.key(ctx.state, detail, true)
  else if (type === 3) input.key(ctx.state, detail, false)
  void root
  return null
}

const grab_control = (ctx, r) => {
  r.skip(4)
  return null
}
