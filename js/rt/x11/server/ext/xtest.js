// XTEST 2.2 — synthetic pointer and keyboard input.

import { XTEST } from 'rt:x11/server/protocol/xtest.js'
import {
  attached_source_id, core_master, device_record, master_for_keyboard, master_for_pointer, master_of_device, pointer_of,
} from 'rt:x11/server/input/masters.js'

const NO_INPUT = Object.freeze({ motion: () => null, button: () => null, key: () => null })
const KEY_TYPES = new Set([2, 3])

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

const target_of = (state, deviceid, keyboard) => {
  if (deviceid === 0 || deviceid === undefined || deviceid === null) {
    const master = core_master(state)
    return { master, sourceid: null }
  }
  const device = device_record(state, deviceid)
  if (device === null) return null
  const direct = keyboard ? master_for_keyboard(state, deviceid) : master_for_pointer(state, deviceid)
  const master = direct ?? master_of_device(state, deviceid)
  if (master === null) return null
  return { master, sourceid: device.use === 'slave' ? device.id : null }
}

const source_of = (state, target, keyboard) => {
  const master = target.master
  const master_id = keyboard ? master?.keyboardId ?? 3 : master?.pointerId ?? 2
  const sourceid = target.sourceid ?? attached_source_id(state, master, keyboard ? 'keyboard' : 'pointer')
  return { deviceid: master_id, sourceid, master: true }
}

const is_pressed = (state, number, master) => {
  const pointer = pointer_of(state, master) ?? state.input.pointer
  return (pointer.buttons & (1 << (number - 1))) === 0
}

const fake_input = (ctx, r) => {
  const type = r.u8()
  const detail = r.u8()
  r.skip(2)
  const time = r.u32()
  const root = r.u32()
  r.skip(8)
  const rootX = r.i16()
  const rootY = r.i16()
  r.skip(4)
  r.skip(2)
  r.skip(1)
  const deviceid = r.u8()
  if (time !== 0) ctx.state.time = time
  const state = ctx.state
  const keyboard = KEY_TYPES.has(type)
  const target = target_of(state, deviceid, keyboard)
  if (target === null) return null
  const master = target.master
  const source = source_of(state, target, keyboard)
  const input = input_hooks(state)
  if (type === 6 && detail === 1) {
    const pointer = pointer_of(state, master) ?? state.input.pointer
    input.motion(state, pointer.x + rootX, pointer.y + rootY, null, null, source, master)
  } else if (type === 0 || type === 6) {
    input.motion(state, rootX, rootY, null, null, source, master)
  } else if (type === 1) {
    input.button(state, detail, is_pressed(state, detail, master), source, master)
  } else if (type === 4) {
    input.button(state, detail, true, source, master)
  } else if (type === 5) {
    input.button(state, detail, false, source, master)
  } else if (type === 2) {
    input.key(state, detail, true, source, master)
  } else if (type === 3) {
    input.key(state, detail, false, source, master)
  }
  void root
  return null
}

const grab_control = (ctx, r) => {
  r.skip(4)
  return null
}
