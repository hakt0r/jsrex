import { CORE, EVENT } from '../protocol/opcodes.js'
import { mapping_notify_event } from '../protocol/events.js'
import { writer } from '../protocol/writer.js'
import {
  KEYCODE_MAX, KEYCODE_MIN, MODIFIER_NAMES, keyboard_mapping, keysyms_per_keycode, modifier_map,
} from '../keymap.js'
import { core_symbols } from '../ext/xkb-model.js'
import { model_of_state } from '../ext/xkb-state.js'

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
const noop = () => {}

const refresh_wayland = (state) => {
  if (typeof state.waylandKeymapRefresh !== 'function') return
  Promise.resolve(state.waylandKeymapRefresh()).catch(noop)
}

const broadcast_mapping = (state, request, firstKeycode, count) => {
  for (const client of state.clients) {
    if (client.closed) continue
    client.out.push(mapping_notify_event(client.sequence, { request, firstKeycode, count }, client.little))
  }
  refresh_wayland(state)
}

const core_mapping = (state, first, count, per) => {
  const model = model_of_state(state)
  const overrides = state.keymap
  const out = new Uint32Array(count * per)
  for (let index = 0; index < count; index++) {
    const code = first + index
    const legacy = overrides?.get?.(code)
    const syms = legacy ?? core_symbols(model, code, 0)
    for (let column = 0; column < per; column++) out[index * per + column] = syms[column] ?? 0
  }
  return out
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
  const model = model_of_state(ctx.state)
  for (let i = 0; i < count; i++) {
    const keycode = firstKeycode + i
    if (keycode < KEYCODE_MIN || keycode > KEYCODE_MAX) continue
    const symbols = [0, 0, 0, 0]
    for (let level = 0; level < per && level < symbols.length; level++) symbols[level] = keysyms[i * per + level] ?? 0
    overrides.set(keycode, symbols)
    const key = model.keys.get(keycode)
    if (key !== undefined) {
      key.groups[0] = symbols.slice(0, Math.max(key.width, 1))
      key.width = Math.max(1, symbols.filter((value) => value !== 0).length)
    }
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
  const model = model_of_state(ctx.state)
  const per = ctx.state.keymapPer ?? Math.max(keysyms_per_keycode, model.width ?? keysyms_per_keycode)
  const mapping = core_mapping(ctx.state, firstKeycode, count, per)
  return ctx.reply(per, (w) => {
    w.pad(24)
    for (const keysym of mapping) w.u32(keysym)
  })
}

const apply_control = (ctx, mask, values) => {
  const controls = input(ctx.state).keyboard_control(ctx.state)
  if (mask & Toggle.KeyClickPercent) controls.keyClickPercent = values.keyClickPercent
  if (mask & Toggle.BellPercent) controls.bellPercent = values.bellPercent
  if (mask & Toggle.BellPitch) controls.bellPitch = values.bellPitch
  if (mask & Toggle.BellDuration) controls.bellDuration = values.bellDuration
  if (mask & Toggle.LedMode) controls.ledMode = values.ledMode
  if (mask & Toggle.Led) {
    const mode = values.hasLedMode ? values.ledMode : 1
    input(ctx.state).set_leds(ctx.state, mode === 0 ? 0 : values.led)
  }
  if (mask & Toggle.AutoRepeatMode) ctx.state.input.keyboard.repeatEnabled = values.autoRepeatMode !== 0
}

const read_control_values = (mask, r) => {
  const values = { hasLedMode: (mask & Toggle.LedMode) !== 0 }
  if (mask & Toggle.KeyClickPercent) values.keyClickPercent = r.i32()
  if (mask & Toggle.BellPercent) values.bellPercent = r.i32()
  if (mask & Toggle.BellPitch) values.bellPitch = r.i32()
  if (mask & Toggle.BellDuration) values.bellDuration = r.i32()
  if (mask & Toggle.Led) values.led = r.u32()
  if (mask & Toggle.LedMode) values.ledMode = r.u32()
  if (mask & Toggle.Key) values.key = r.u32()
  if (mask & Toggle.AutoRepeatMode) values.autoRepeatMode = r.u32()
  return values
}

const change_keyboard_control = (ctx) => {
  const r = ctx.req.r
  const mask = r.u32()
  const values = read_control_values(mask, r)
  apply_control(ctx, mask, values)
  return null
}

const get_keyboard_control = (ctx) => {
  const keyboard = ctx.state.input.keyboard
  const controls = input(ctx.state).keyboard_control(ctx.state)
  return ctx.reply(keyboard.repeatEnabled ? 1 : 0, (w) => {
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
  const source = state.modifierMap ?? model_of_state(state).modmap
  const map = modifier_map(source)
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
  const model = model_of_state(ctx.state)
  model.modmap = map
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
