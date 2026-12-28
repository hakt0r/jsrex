// XInputExtension — XI2 device class encoding and device id allocation.

import { XINPUT_CLASS } from 'rt:x11/server/protocol/xinput.js'
import { fp3232 } from './xinput-wire.js'
import { TABLE } from 'rt:x11/server/keymap.js'
import { master_of_device, pointer_of } from '../input/masters.js'

const LEGACY_BUTTONS = 5
const LEGACY_INCREMENT = 1 / 120

export const allocate_device_id = (state) => {
  let id = state.input.nextDeviceId ?? 6
  while (state.input.devices.some((device) => device.id === id)) id += 1
  state.input.nextDeviceId = id + 1
  return id
}

export const use_of = (device) => {
  if (device.use === 'master') return device.type === 'keyboard' ? 2 : 1
  if ((device.attachment ?? 0) === 0) return 5
  return device.type === 'keyboard' ? 4 : 3
}

const key_codes_of = (device) => {
  if (Array.isArray(device.keyCodes)) return device.keyCodes
  if (device.type !== 'keyboard') return []
  return [...TABLE.keys()].sort((left, right) => left - right)
}

const legacy_valuators = (state, device) => {
  const master = master_of_device(state, device.id)
  const pointer = pointer_of(state, master) ?? state.input.pointer
  const base = device.scroll === true ? [2, 3] : []
  return [0, 1, ...base].map((number) => {
    const vertical = number === 1
    const scroll = number >= 2
    const maximum = vertical ? state.screen.height : state.screen.width
    const value = vertical ? pointer.y : pointer.x
    return scroll
      ? { number, min: -10000, max: 10000, value: 0, mode: 0, resolution: 0 }
      : { number, min: 0, max: maximum, value, mode: 1, resolution: 0 }
  })
}

const valuators_of = (state, device) =>
  Array.isArray(device.valuators)
    ? device.valuators
    : device.type === 'pointer' ? legacy_valuators(state, device) : []

const legacy_scrolls = () => [
  { number: 2, type: 1, flags: 2, increment: LEGACY_INCREMENT },
  { number: 3, type: 2, flags: 2, increment: LEGACY_INCREMENT },
]

const scrolls_of = (device) => {
  if (Array.isArray(device.scrolls)) return device.scrolls
  return device.type === 'pointer' && device.scroll === true ? legacy_scrolls() : []
}

const buttons_of = (device) =>
  device.type === 'keyboard' ? 0 : (device.buttons ?? LEGACY_BUTTONS)

export const classes_of = (state, device) => {
  const classes = []
  const keys = key_codes_of(device)
  if (keys.length > 0) {
    classes.push({
      type: XINPUT_CLASS.Key, length: 2 + keys.length,
      write: (w) => {
        w.u16(XINPUT_CLASS.Key).u16(2 + keys.length).u16(device.id).u16(keys.length)
        for (const code of keys) w.u32(code)
      },
    })
  }
  const buttons = buttons_of(device)
  if (buttons > 0) {
    const words = Math.ceil(buttons / 32)
    classes.push({
      type: XINPUT_CLASS.Button, length: 2 + words + buttons,
      write: (w) => {
        w.u16(XINPUT_CLASS.Button).u16(2 + words + buttons).u16(device.id).u16(buttons)
        for (let i = 0; i < words; i++) w.u32(0)
        for (let i = 0; i < buttons; i++) w.u32(0)
      },
    })
  }
  for (const valuator of valuators_of(state, device)) {
    classes.push({
      type: XINPUT_CLASS.Valuator, length: 11,
      write: (w) => {
        w.u16(XINPUT_CLASS.Valuator).u16(11).u16(device.id).u16(valuator.number).u32(0)
        fp3232(w, valuator.min)
        fp3232(w, valuator.max)
        fp3232(w, valuator.value ?? 0)
        w.u32(valuator.resolution ?? 0).u8(valuator.mode ?? 0).u8(0).u16(0)
      },
    })
  }
  for (const scroll of scrolls_of(device)) {
    classes.push({
      type: XINPUT_CLASS.Scroll, length: 6,
      write: (w) => {
        w.u16(XINPUT_CLASS.Scroll).u16(6).u16(device.id).u16(scroll.number)
        w.u16(scroll.type).u16(0).u32(scroll.flags)
        fp3232(w, scroll.increment)
      },
    })
  }
  if (device.touch !== null && device.touch !== undefined) {
    classes.push({
      type: XINPUT_CLASS.Touch, length: 2,
      write: (w) => {
        w.u16(XINPUT_CLASS.Touch).u16(2).u16(device.id).u8(device.touch.mode).u8(device.touch.numTouches)
      },
    })
  }
  if (device.gesture !== null && device.gesture !== undefined) {
    classes.push({
      type: XINPUT_CLASS.Gesture, length: 2,
      write: (w) => {
        w.u16(XINPUT_CLASS.Gesture).u16(2).u16(device.id).u8(device.gesture.numTouches).u8(0)
      },
    })
  }
  return classes
}

export const write_classes = (w, state, device) => {
  for (const entry of classes_of(state, device)) entry.write(w)
}

export const write_device = (w, state, device) => {
  const name = device.name ?? ''
  const classes = classes_of(state, device)
  w.u16(device.id).u16(use_of(device)).u16(attachment_of(state, device))
  w.u16(classes.length).u16(name.length).u8(device.enabled === false ? 0 : 1).u8(0)
  w.string8(name)
  w.align()
  for (const entry of classes) entry.write(w)
}

const paired_master = (state, device) => {
  if (device.paired !== undefined && device.paired !== null) return state.input.devices.find((other) => other.id === device.paired) ?? null
  const core = state.input?.core
  if (core !== undefined && core !== null && (device.id === core.pointer || device.id === core.keyboard)) {
    const coreId = device.type === 'pointer' ? core.keyboard : core.pointer
    const found = state.input.devices.find((other) => other.id === coreId)
    if (found !== undefined && found.type !== device.type) return found
  }
  return state.input.devices.find((other) => other.use === 'master' && other.type !== device.type) ?? null
}

export const attachment_of = (state, device) =>
  device.use === 'master' ? paired_master(state, device)?.id ?? 0 : device.attachment ?? 0
