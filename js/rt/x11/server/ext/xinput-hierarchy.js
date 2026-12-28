// XInputExtension — XIChangeHierarchy master/slave changes and their events.

import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { XINPUT_ERROR, XINPUT_HIERARCHY, XINPUT_HIERARCHY_FLAG } from 'rt:x11/server/protocol/xinput.js'
import { allocate_device_id, attachment_of, use_of } from './xinput-device.js'
import { deliver_xi_device_changed, deliver_xi_hierarchy } from './xinput-events.js'

const BAD_DEVICE = XINPUT_ERROR.BadDevice
const CORE_MASTER = Object.freeze({ pointer: 2, keyboard: 3 })
const LEGACY_BUTTONS = 5

const bad_device = (ctx, id) => ctx.error(ctx.extension.firstError + BAD_DEVICE, id)

const find_device = (state, id) => state.input.devices.find((device) => device.id === id) ?? null

const info_of = (state, device, flags) => ({
  deviceid: device.id,
  attachment: device.use === 'master' ? attachment_of(state, device) : device.attachment ?? 0,
  use: use_of(device),
  enabled: device.enabled !== false,
  flags,
})

const create_master = (state, name, type, enabled, paired) => {
  const id = allocate_device_id(state)
  const device = {
    id, name, use: 'master', type, attachment: 0, enabled, paired,
  }
  if (type === 'pointer') Object.assign(device, { buttons: LEGACY_BUTTONS, axes: 2, scroll: true })
  state.input.devices.push(device)
  return device
}

const live_hooks = (state) => state.hooks?.ext?.input ?? state.hooks?.input ?? {}

const add_live_master = (state, pointer, keyboard, name, enabled) => {
  if (!(state.input?.masters instanceof Map)) return null
  const hook = live_hooks(state).add_master ?? state.hooks?.input?.add_master
  if (typeof hook !== 'function') return null
  const pair = hook(state, { pointerId: pointer.id, keyboardId: keyboard.id, name, enabled })
  if (pair !== null && pair !== undefined) state.hooks?.cursor?.set_cursor?.(state, 'default', pair)
  return pair
}

const remove_live_masters = (state, removedIds) => {
  if (!(state.input?.masters instanceof Map)) return
  const hook = live_hooks(state).remove_master ?? state.hooks?.input?.remove_master
  const pairs = [...state.input.masters.values()].filter((pair) => removedIds.has(pair.pointerId) || removedIds.has(pair.keyboardId))
  for (const pair of pairs) {
    if (typeof hook === 'function') hook(state, pair)
    state.input.masters.delete(pair.pointerId)
  }
}

const add_master_change = (ctx, r) => {
  const nameLength = r.u16()
  r.u8()
  const enabled = r.u8() !== 0
  if (nameLength === 0) return ctx.error(ERROR.Value, XINPUT_HIERARCHY.AddMaster)
  const name = r.string8(nameLength)
  const pointer = create_master(ctx.state, name, 'pointer', enabled, 0)
  const keyboard = create_master(ctx.state, name, 'keyboard', enabled, pointer.id)
  pointer.paired = keyboard.id
  add_live_master(ctx.state, pointer, keyboard, name, enabled)
  const flags = XINPUT_HIERARCHY_FLAG.MasterAdded
  deliver_xi_hierarchy(ctx.state, flags, [
    info_of(ctx.state, pointer, flags),
    info_of(ctx.state, keyboard, flags),
  ])
  return null
}

const destination_for = (state, slaveType, returnMode, targetId) => {
  if (returnMode !== XINPUT_HIERARCHY.AttachToMaster) return 0
  const target = find_device(state, targetId)
  return target !== null && target.use === 'master' && target.type === slaveType ? target.id : 0
}

const remove_master_change = (ctx, r) => {
  const id = r.u16()
  const returnMode = r.u8()
  r.pad(1)
  const returnPointer = r.u16()
  const returnKeyboard = r.u16()
  const device = find_device(ctx.state, id)
  if (device === null || device.use !== 'master') return bad_device(ctx, id)
  if (id === CORE_MASTER[device.type]) return bad_device(ctx, id)
  if (returnMode !== XINPUT_HIERARCHY.AttachToMaster && returnMode !== XINPUT_HIERARCHY.Floating) {
    return ctx.error(ERROR.Value, returnMode)
  }
  const paired = device.paired !== undefined && device.paired !== null
    ? find_device(ctx.state, device.paired)
    : ctx.state.input.devices.find((other) => other.use === 'master' && other.type !== device.type) ?? null
  const removed = paired === null ? [device] : [device, paired]
  const removedIds = new Set(removed.map((entry) => entry.id))
  const infos = []
  const moved = []
  for (const slave of ctx.state.input.devices) {
    if (slave.use !== 'slave' || !removedIds.has(slave.attachment)) continue
    const targetId = slave.type === 'keyboard' ? returnKeyboard : returnPointer
    const destination = removedIds.has(targetId) ? 0 : destination_for(ctx.state, slave.type, returnMode, targetId)
    if (slave.attachment === destination) continue
    slave.attachment = destination
    const flags = XINPUT_HIERARCHY_FLAG.SlaveDetached |
      (destination === 0 ? 0 : XINPUT_HIERARCHY_FLAG.SlaveAttached)
    infos.push(info_of(ctx.state, slave, flags))
    moved.push({ slave, destination })
  }
  const masterFlags = XINPUT_HIERARCHY_FLAG.MasterRemoved
  for (const entry of removed) {
    infos.push({ deviceid: entry.id, attachment: 0, use: use_of(entry), enabled: entry.enabled !== false, flags: masterFlags })
  }
  remove_live_masters(ctx.state, removedIds)
  ctx.state.input.devices = ctx.state.input.devices.filter((other) => !removedIds.has(other.id))
  const flags = infos.reduce((all, info) => all | info.flags, 0)
  deliver_xi_hierarchy(ctx.state, flags, infos)
  for (const entry of moved) {
    if (entry.destination !== 0) deliver_xi_device_changed(ctx.state, entry.slave, entry.destination)
  }
  return null
}

const attach_slave_change = (ctx, r) => {
  const id = r.u16()
  const masterId = r.u16()
  const slave = find_device(ctx.state, id)
  const master = find_device(ctx.state, masterId)
  if (slave === null || slave.use !== 'slave') return bad_device(ctx, id)
  if (master === null || master.use !== 'master') return bad_device(ctx, masterId)
  if (slave.type !== master.type) return ctx.error(ERROR.Match, id)
  slave.attachment = masterId
  const flags = XINPUT_HIERARCHY_FLAG.SlaveAttached
  deliver_xi_hierarchy(ctx.state, flags, [info_of(ctx.state, slave, flags)])
  deliver_xi_device_changed(ctx.state, slave, masterId)
  return null
}

const detach_slave_change = (ctx, r) => {
  const id = r.u16()
  r.pad(2)
  const slave = find_device(ctx.state, id)
  if (slave === null || slave.use !== 'slave') return bad_device(ctx, id)
  slave.attachment = 0
  const flags = XINPUT_HIERARCHY_FLAG.SlaveDetached
  deliver_xi_hierarchy(ctx.state, flags, [info_of(ctx.state, slave, flags)])
  return null
}

export const change_hierarchy = (ctx, r) => {
  const count = r.u16()
  r.pad(2)
  let error = null
  for (let i = 0; i < count && error === null; i++) {
    const start = r.position
    const type = r.u16()
    const length = r.u16()
    const end = start + length * 4
    if (length < 1 || end > r.length) return ctx.error(ERROR.Value, type)
    if (type === XINPUT_HIERARCHY.AddMaster) error = add_master_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.RemoveMaster) error = remove_master_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.AttachSlave) error = attach_slave_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.DetachSlave) error = detach_slave_change(ctx, r)
    else error = ctx.error(ERROR.Value, type)
    r.position = end
  }
  return error
}
