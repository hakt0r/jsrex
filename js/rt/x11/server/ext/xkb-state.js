import { XKB_STATE } from 'rt:x11/server/protocol/xkb.js'
import { MODIFIER_NAMES } from 'rt:x11/server/keymap.js'
import { NO_ACTION, builtin_model, clone_model, decode_action } from './xkb-model.js'
import { create_composer } from './xkb-compose.js'
import { core_master, is_core_master, keyboard_of, resolve_master } from '../input/masters.js'

const wrap_group = (value, count) => {
  const total = Math.max(1, Math.min(4, count || 1))
  return ((value % total) + total) % total
}

const effective_group = (state, count) => wrap_group(state.baseGroup + state.latchedGroup + state.lockedGroup, count)
const effective_mods = (state) => (state.baseMods | state.latchedMods | state.lockedMods) & 0xff

export const snapshot_of_state = (state) => {
  const mods = (state.baseMods | state.latchedMods | state.lockedMods) & 0xff
  return {
    mods,
    baseMods: state.baseMods & 0xff,
    latchedMods: state.latchedMods & 0xff,
    lockedMods: state.lockedMods & 0xff,
    group: state.effectiveGroup ?? state.group ?? 0,
    lockedGroup: state.lockedGroup & 0xff,
    baseGroup: state.baseGroup ?? 0,
    latchedGroup: state.latchedGroup ?? 0,
  }
}

const level_for = (model, key, groupIndex, mods) => {
  const typeIndex = key.kt[groupIndex] ?? 0
  const type = model.types[typeIndex]
  if (type === undefined) return 0
  const masked = mods & (type.mask & 0xff)
  let level = 0
  for (const entry of type.entries) {
    if (entry.active === 0) continue
    if ((entry.mask & 0xff) === masked) level = entry.level
  }
  const groupSyms = key.groups[groupIndex] ?? []
  return Math.min(Math.max(0, level), Math.max(0, groupSyms.length - 1))
}

const key_group = (model, key, effective) => {
  if (key.groupCount <= 1) return 0
  return wrap_group(effective, key.groupCount)
}

const action_slot = (key, groupIndex, level) => {
  if (key.actions === null || key.actions === undefined) return null
  return key.actions[groupIndex * key.width + level] ?? NO_ACTION
}

export const keysym_of = (model, keycode, mods, group) => {
  const key = model.keys.get(keycode)
  if (key === undefined) return 0
  const keyGroup = key_group(model, key, group)
  const level = level_for(model, key, keyGroup, mods)
  return key.groups[keyGroup]?.[level] ?? 0
}

export const leds_of_snapshot = (snapshot) => {
  const locked = snapshot.lockedMods & 0xff
  return (locked & 0x02 ? 0x01 : 0) | (locked & 0x10 ? 0x02 : 0) | (locked & 0x20 ? 0x04 : 0)
}

export const changed_between = (before, after) =>
  (before.mods !== after.mods ? XKB_STATE.ModifierState : 0) |
  (before.baseMods !== after.baseMods ? XKB_STATE.ModifierBase : 0) |
  (before.latchedMods !== after.latchedMods ? XKB_STATE.ModifierLatch : 0) |
  (before.lockedMods !== after.lockedMods ? XKB_STATE.ModifierLock : 0) |
  (before.group !== after.group ? XKB_STATE.GroupState : 0) |
  (before.baseGroup !== after.baseGroup ? XKB_STATE.GroupBase : 0) |
  (before.latchedGroup !== after.latchedGroup ? XKB_STATE.GroupLatch : 0) |
  (before.lockedGroup !== after.lockedGroup ? XKB_STATE.GroupLock : 0)

export const is_modifier_key = (model, keycode) => {
  const key = model.keys.get(keycode)
  if (key === undefined) return false
  for (const name of MODIFIER_NAMES) if (model.modmap?.[name]?.includes(keycode)) return true
  if (key.actions !== null && key.actions !== undefined) {
    for (const action of key.actions) {
      const type = action[0]
      if (type >= 1 && type <= 6) return true
    }
  }
  return key.vmods !== 0
}

export const apply_action = (state, action, model, onRelease = null) => {
  const decoded = decode_action(action)
  if (decoded.type === 0) return
  if (decoded.type === 1) {
    state.baseMods = (state.baseMods | decoded.realMods) & 0xff
    if (onRelease !== null) onRelease.mods = decoded.realMods
    return
  }
  if (decoded.type === 2) {
    state.latchedMods = (state.latchedMods | decoded.realMods) & 0xff
    return
  }
  if (decoded.type === 3) {
    const mods = decoded.realMods & 0xff
    for (let bit = 0; bit < 8; bit++) {
      if ((mods & (1 << bit)) === 0) continue
      const held = (state.lockedMods & (1 << bit)) !== 0
      if (held && (decoded.flags & 2) === 0) state.lockedMods &= ~(1 << bit)
      if (!held && (decoded.flags & 1) === 0) state.lockedMods |= 1 << bit
    }
    state.lockedMods &= 0xff
    return
  }
  if (decoded.type === 4) {
    const previous = state.baseGroup
    state.baseGroup = (decoded.flags & 4) !== 0 ? decoded.group : state.baseGroup + decoded.group
    if (onRelease !== null) onRelease.baseGroup = previous
    return
  }
  if (decoded.type === 5) {
    state.latchedGroup = (decoded.flags & 4) !== 0 ? decoded.group : state.latchedGroup + decoded.group
    return
  }
  if (decoded.type === 6) {
    state.lockedGroup = (decoded.flags & 4) !== 0
      ? wrap_group(decoded.group, model.groups)
      : wrap_group(state.lockedGroup + decoded.group, model.groups)
  }
}

export const create_session = (model) => {
  const state = {
    baseMods: 0, latchedMods: 0, lockedMods: 0,
    baseGroup: 0, latchedGroup: 0, lockedGroup: 0, effectiveGroup: 0,
  }
  const pressed = new Map()
  const composer = create_composer()
  const snapshot = () => {
    state.effectiveGroup = effective_group(state, model.groups)
    return snapshot_of_state(state)
  }
  const update_key = (keycode, pressedDown) => {
    const before = snapshot()
    const key = model.keys.get(keycode)
    if (key !== undefined) {
      if (pressedDown) {
        const group = key_group(model, key, effective_group(state, model.groups))
        const level = level_for(model, key, group, effective_mods(state))
        const action = action_slot(key, group, level)
        const release = {}
        apply_action(state, action, model, release)
        if (release.mods !== undefined || release.baseGroup !== undefined) pressed.set(keycode, release)
      } else {
        const release = pressed.get(keycode)
        if (release !== undefined) {
          pressed.delete(keycode)
          if (release.mods !== undefined) state.baseMods &= ~release.mods & 0xff
          if (release.baseGroup !== undefined) state.baseGroup = release.baseGroup
        }
      }
    }
    return { before, after: snapshot() }
  }
  const latch_lock = (fields) => {
    const before = snapshot()
    const lockedMask = fields.affectModLocks ?? 0
    const latchedMask = fields.affectModLatches ?? 0
    state.lockedMods = ((state.lockedMods & ~lockedMask) | ((fields.modLocks ?? 0) & lockedMask)) & 0xff
    state.latchedMods = ((state.latchedMods & ~latchedMask) | ((fields.modLatches ?? 0) & latchedMask)) & 0xff
    if (fields.lockGroup === true) state.lockedGroup = fields.groupLock & 0xff
    if (fields.latchGroup === true) state.latchedGroup = fields.groupLatch
    return { before, after: snapshot() }
  }
  const keysym = (keycode) => {
    const snap = snapshot()
    return keysym_of(model, keycode, snap.mods, snap.group)
  }
  const text = (keycode) => {
    const value = composer.feed(keysym(keycode))
    return value ?? ''
  }
  return { model, native: false, state, snapshot, update_key, latch_lock, keysym, text, dispose: () => null }
}

const seed_session = (session, keyboard) => {
  if (keyboard === undefined || keyboard === null) return session
  session.state.baseMods = ((keyboard.shift ? 0x01 : 0) | (keyboard.control ? 0x04 : 0) |
    (keyboard.mod1 ? 0x08 : 0) | (keyboard.mod2 ? 0x10 : 0) | (keyboard.mod3 ? 0x20 : 0) |
    (keyboard.mod4 ? 0x40 : 0) | (keyboard.mod5 ? 0x80 : 0)) & 0xff
  session.state.latchedMods = (keyboard.latchedMods ?? 0) & 0xff
  session.state.lockedMods = (keyboard.lockedMods ?? 0) & 0xff
  session.state.lockedGroup = (keyboard.lockedGroup ?? 0) & 0xff
  session.state.baseGroup = (keyboard.baseGroup ?? keyboard.group ?? 0) & 0xff
  session.state.latchedGroup = (keyboard.latchedGroup ?? 0) & 0xff
  return session
}

const master_keyboard = (state, master) => {
  const resolved = master === null || master === undefined ? core_master(state) : resolve_master(state, master)
  return { resolved, keyboard: keyboard_of(state, resolved) ?? state.input?.keyboard }
}

export const ensure_session = (state, master = null) => {
  const { resolved, keyboard } = master_keyboard(state, master)
  if (resolved !== null && resolved !== undefined && !is_core_master(state, resolved)) {
    const model = model_of_state(state)
    if (keyboard?.xkb?.update_key === undefined || keyboard.xkb.model !== model) {
      if (keyboard !== null && keyboard !== undefined) keyboard.xkb = seed_session(create_session(model), keyboard)
    }
    if (keyboard?.xkb?.update_key !== undefined) return keyboard.xkb
  }
  if (state.xkb?.update_key !== undefined) return state.xkb
  if (state.builtinSession === undefined || state.builtinSession.model !== model_of_state(state)) {
    state.builtinSession = seed_session(create_session(model_of_state(state)), state.input?.keyboard)
  }
  return state.builtinSession
}

export const model_of_state = (state) => {
  if (state.xkb?.model !== undefined) return state.xkb.model
  if (state.keymapModel !== undefined) return state.keymapModel
  if (state.builtinModel === undefined) state.builtinModel = clone_model(builtin_model())
  return state.builtinModel
}

export const session_of_state = (state, master = null) => {
  const { resolved, keyboard } = master_keyboard(state, master)
  if (resolved !== null && resolved !== undefined && !is_core_master(state, resolved)) {
    return keyboard?.xkb?.update_key !== undefined ? keyboard.xkb : null
  }
  return state.xkb?.update_key !== undefined ? state.xkb : (state.builtinSession ?? null)
}

export const write_keyboard_snapshot = (keyboard, snapshot) => {
  if (keyboard === undefined || keyboard === null) return snapshot
  keyboard.shift = (snapshot.baseMods & 0x01) !== 0
  keyboard.lock = (snapshot.lockedMods & 0x02) !== 0
  keyboard.control = (snapshot.baseMods & 0x04) !== 0
  keyboard.mod1 = (snapshot.baseMods & 0x08) !== 0
  keyboard.mod2 = (snapshot.baseMods & 0x10) !== 0
  keyboard.mod3 = (snapshot.baseMods & 0x20) !== 0
  keyboard.mod4 = (snapshot.baseMods & 0x40) !== 0
  keyboard.mod5 = (snapshot.baseMods & 0x80) !== 0
  keyboard.latchedMods = snapshot.latchedMods & 0xff
  keyboard.lockedMods = snapshot.lockedMods & 0xff
  keyboard.group = snapshot.group & 0xff
  keyboard.lockedGroup = snapshot.lockedGroup & 0xff
  keyboard.baseGroup = snapshot.baseGroup ?? 0
  keyboard.latchedGroup = snapshot.latchedGroup ?? 0
  keyboard.leds = leds_of_snapshot(snapshot)
  return snapshot
}

export const sync_keyboard_record = (state, snapshot) => {
  const keyboard = state.input?.keyboard
  if (keyboard === undefined) return snapshot
  return write_keyboard_snapshot(keyboard, snapshot)
}

export const latch_lock_state = (state, fields, master = null) => {
  const session = ensure_session(state, master)
  const { resolved, keyboard: target } = master_keyboard(state, master)
  if (session.latch_lock !== undefined) {
    const result = session.latch_lock(fields)
    if (resolved === null || resolved === undefined || is_core_master(state, resolved)) sync_keyboard_record(state, result.after)
    else write_keyboard_snapshot(target, result.after)
    return changed_between(result.before, result.after)
  }
  const keyboard = target ?? state.input.keyboard
  const lockedMask = fields.affectModLocks ?? 0
  const latchedMask = fields.affectModLatches ?? 0
  keyboard.lockedMods = ((keyboard.lockedMods & ~lockedMask) | ((fields.modLocks ?? 0) & lockedMask)) & 0xff
  keyboard.latchedMods = ((keyboard.latchedMods & ~latchedMask) | ((fields.modLatches ?? 0) & latchedMask)) & 0xff
  if (fields.lockGroup === true) keyboard.lockedGroup = fields.groupLock & 0xff
  if (fields.latchGroup === true) keyboard.group = fields.groupLatch & 0xff
  return XKB_STATE.ModifierLock | XKB_STATE.ModifierLatch | XKB_STATE.GroupLock | XKB_STATE.GroupLatch
}
