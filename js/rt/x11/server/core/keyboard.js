// core/keyboard — keymap, keyboard control, pointer control and modifiers.

import { CORE, EVENT } from '../protocol/opcodes.js'
import { writer } from '../protocol/writer.js'
import {
  KEYCODE_MAX, KEYCODE_MIN, MODIFIER_NAMES, keyboard_mapping, keysyms_per_keycode, modifier_map,
} from '../keymap.js'

const input = (state) => state.hooks.input

const REQUEST_KEYBOARD = 1
const REQUEST_MODIFIER = 0
const AUTO_REPEAT_BYTES = 32

const Toggle = Object.freeze({
  KeyClickPercent: 0x01,
  BellPercent: 0x02,
  BellPitch: 0x04,
  BellDuration: 0x08,
  Led: 0x10,
  LedMode: 0x20,
  Key: 0x40,
  AutoRepeatMode: 0x80,
})

const overrides_of = (state) => state.keymap ?? (state.keymap = new Map())

const broadcast_mapping = (state, request, firstKeycode, count) => {
  for (const client of state.clients) {
    if (client.closed) continue
    const w = writer({ little: client.little, size: 32 })
    w.u8(EVENT.MappingNotify).u8(request).u16(client.sequence & 0xffff)
    w.u8(firstKeycode).u8(count).pad(26)
    client.out.push(w.finish())
  }
}

const change_keyboard_mapping = (ctx) => {
  const r = ctx.req.r
  const count = ctx.req.data
  const firstKeycode = r.u8()
  const per = r.u8()
  r.pad(2)
  if (per === 0) return null
  const keysyms = []
  for (let i = 0; i < count * per; i++) keysyms.push(r.u32())
  const overrides = overrides_of(ctx.state)
  for (let i = 0; i < count; i++) {
    const keycode = firstKeycode + i
    if (keycode < KEYCODE_MIN || keycode > KEYCODE_MAX) continue
    const symbols = [0, 0, 0, 0]
    for (let level = 0; level < per && level < symbols.length; level++) symbols[level] = keysyms[i * per + level] ?? 0
    overrides.set(keycode, symbols)
  }
  ctx.state.keymapPer = per
  broadcast_mapping(ctx.state, REQUEST_KEYBOARD, firstKeycode, count)
  return null
}

const get_keyboard_mapping = (ctx) => {
  const r = ctx.req.r
  const firstKeycode = r.u8()
  const count = r.u8()
  r.pad(2)
  const per = ctx.state.keymapPer ?? keysyms_per_keycode
  const mapping = keyboard_mapping(firstKeycode, count, per, ctx.state.keymap)
  return ctx.reply(per, (w) => {
    w.pad(24)
    for (const keysym of mapping) w.u32(keysym)
  })
}

const apply_control = (ctx, mask) => {
  const r = ctx.req.r
  const controls = input(ctx.state).keyboard_control(ctx.state)
  if (mask & Toggle.KeyClickPercent) controls.keyClickPercent = r.i8()
  if (mask & Toggle.BellPercent) controls.bellPercent = r.i8()
  if (mask & Toggle.BellPitch) controls.bellPitch = r.i16()
  if (mask & Toggle.BellDuration) controls.bellDuration = r.i16()
  if (mask & Toggle.Led) input(ctx.state).set_leds(ctx.state, r.u32())
  if (mask & Toggle.LedMode) controls.ledMode = r.u8()
  if (mask & Toggle.Key) r.u8()
  if (mask & Toggle.AutoRepeatMode) ctx.state.input.keyboard.repeatEnabled = r.u8() !== 0
}

const change_keyboard_control = (ctx) => {
  const mask = ctx.req.data | (ctx.req.r.u32() << 8)
  apply_control(ctx, mask)
  return null
}

const get_keyboard_control = (ctx) => {
  const keyboard = ctx.state.input.keyboard
  const controls = input(ctx.state).keyboard_control(ctx.state)
  return ctx.reply(keyboard.repeatEnabled ? 1 : 0, (w) => {
    w.length = 8
    w.u32(keyboard.leds)
    w.u8(controls.keyClickPercent)
    w.u8(controls.bellPercent)
    w.i16(controls.bellPitch)
    w.i16(controls.bellDuration)
    w.pad(2)
    w.bytes(per_key_repeat(keyboard.repeatEnabled))
  })
}

const per_key_repeat = (enabled) => {
  const bytes = new Uint8Array(AUTO_REPEAT_BYTES)
  if (enabled) bytes.fill(0xff)
  return bytes
}

const change_pointer_control = (ctx) => {
  const r = ctx.req.r
  r.i16()
  r.i16()
  r.i16()
  r.u8()
  r.u8()
  return null
}

const get_pointer_control = (ctx) =>
  ctx.reply(0, (w) => w.u16(1).u16(1).u16(0))

const set_pointer_mapping = (ctx) => {
  const count = ctx.req.data
  ctx.state.pointerMap = Array.from(ctx.req.r.take(count))
  return ctx.reply(0)
}

const get_pointer_mapping = (ctx) => {
  const map = ctx.state.pointerMap ?? [1, 2, 3]
  return ctx.reply(map.length, (w) => w.pad(24).bytes(Uint8Array.from(map)))
}

const modifier_groups = (state) => {
  const map = modifier_map(state.modifierMap)
  return MODIFIER_NAMES.map((name) => map[name])
}

const set_modifier_mapping = (ctx) => {
  const per = ctx.req.data
  const raw = ctx.req.r.take(per * MODIFIER_NAMES.length)
  const map = {}
  MODIFIER_NAMES.forEach((name, index) => {
    const codes = []
    for (let i = 0; i < per; i++) {
      const keycode = raw[index * per + i]
      if (keycode !== 0) codes.push(keycode)
    }
    map[name] = codes
  })
  ctx.state.modifierMap = map
  broadcast_mapping(ctx.state, REQUEST_MODIFIER, 0, 0)
  return ctx.reply(0)
}

const get_modifier_mapping = (ctx) => {
  const groups = modifier_groups(ctx.state)
  const per = Math.max(...groups.map((group) => group.length), 1)
  const keycodes = new Uint8Array(per * MODIFIER_NAMES.length)
  groups.forEach((group, index) => {
    for (let i = 0; i < group.length && i < per; i++) keycodes[index * per + i] = group[i]
  })
  return ctx.reply(per, (w) => w.pad(24).bytes(keycodes))
}

export const KEYBOARD_HANDLERS = {
  [CORE.ChangeKeyboardMapping]: change_keyboard_mapping,
  [CORE.GetKeyboardMapping]: get_keyboard_mapping,
  [CORE.ChangeKeyboardControl]: change_keyboard_control,
  [CORE.GetKeyboardControl]: get_keyboard_control,
  [CORE.ChangePointerControl]: change_pointer_control,
  [CORE.GetPointerControl]: get_pointer_control,
  [CORE.SetPointerMapping]: set_pointer_mapping,
  [CORE.GetPointerMapping]: get_pointer_mapping,
  [CORE.SetModifierMapping]: set_modifier_mapping,
  [CORE.GetModifierMapping]: get_modifier_mapping,
}
