// masters — resolve master pair records from the input state without assuming
// the core pair. All lookups fall back to the core master when a caller omits
// or cannot resolve a specific master.

const CURSOR_ALIASES = Object.freeze([
  ['cursor', 'image'],
  ['cursorPixels', 'pixels'],
  ['cursorMask', 'mask'],
  ['cursorHot', 'hotspot'],
  ['cursorVisible', 'visible'],
  ['pointerCursor', 'resourceId'],
  ['cursorSerial', 'serial'],
  ['cursorSerialMark', 'serialMark'],
  ['cursorImage', 'imageHandle'],
  ['cursorHidden', 'hidden'],
  ['xiCursor', 'xi'],
])

const bound_states = new WeakSet()

const numeric = (value) => {
  if (typeof value === 'number') return value
  if (typeof value === 'string' && value.trim() !== '') {
    const parsed = Number(value)
    return Number.isFinite(parsed) ? parsed : null
  }
  return null
}

const masters_map = (state) => {
  const masters = state?.input?.masters
  return masters instanceof Map ? masters : null
}

export const masters_of = (state) => masters_map(state)

const core_master_raw = (state) => {
  const masters = masters_map(state)
  if (masters === null) return null
  const pointer = state?.input?.core?.pointer ?? 2
  return masters.get(pointer) ?? null
}

const migrate_cursor_aliases = (state, cursor) => {
  for (const [property, field] of CURSOR_ALIASES) {
    if (!Object.prototype.hasOwnProperty.call(state, property)) continue
    const value = state[property]
    if (value !== undefined) cursor[field] = value
  }
}

const define_cursor_alias = (state, property, field) => {
  Object.defineProperty(state, property, {
    enumerable: true,
    configurable: true,
    get: () => core_master_raw(state)?.cursor?.[field],
    set: (value) => {
      const cursor = core_master_raw(state)?.cursor
      if (cursor !== undefined && cursor !== null) cursor[field] = value
    },
  })
}

export const bind_state_aliases = (state) => {
  if (state === null || typeof state !== 'object' || bound_states.has(state)) return state
  const master = core_master_raw(state)
  if (master === null) return state
  migrate_cursor_aliases(state, master.cursor)
  for (const [property, field] of CURSOR_ALIASES) define_cursor_alias(state, property, field)
  bound_states.add(state)
  return state
}

export const core_master = (state) => {
  bind_state_aliases(state)
  return core_master_raw(state)
}

const master_pair_by_id = (masters, id) => {
  if (id === null || id === undefined) return null
  for (const master of masters.values()) {
    if (master.pointerId === id || master.keyboardId === id) return master
  }
  return null
}

export const master_of_device = (state, deviceOrId) => {
  bind_state_aliases(state)
  const masters = masters_map(state)
  if (masters === null) return null
  const id = numeric(typeof deviceOrId === 'object' && deviceOrId !== null ? deviceOrId.id : deviceOrId)
  if (id === null) return null
  const direct = master_pair_by_id(masters, id)
  if (direct !== null) return direct
  const device = state?.input?.devices?.find((entry) => entry.id === id) ?? null
  if (device === null) return null
  const attachment = device.attachment ?? 0
  if (attachment === 0) return null
  return master_pair_by_id(masters, attachment)
}

export const resolve_master = (state, master = null) => {
  if (master !== null && typeof master === 'object') return master
  bind_state_aliases(state)
  const masters = masters_map(state)
  if (master !== null && master !== undefined) {
    const id = numeric(master)
    if (id === null) return null
    return master_pair_by_id(masters, id) ?? masters?.get(id) ?? null
  }
  return core_master(state)
}

export const pointer_of = (state, master = null) => {
  const resolved = resolve_master(state, master)
  if (resolved?.pointer !== undefined) return resolved.pointer
  if (master === null || master === undefined) return state?.input?.pointer ?? null
  return null
}

export const keyboard_of = (state, master = null) => {
  const resolved = resolve_master(state, master)
  if (resolved?.keyboard !== undefined) return resolved.keyboard
  if (master === null || master === undefined) return state?.input?.keyboard ?? null
  return null
}

const source_id = (source) => {
  if (source === null || source === undefined) return null
  if (typeof source === 'number') return source
  if (typeof source === 'string') return numeric(source)
  if (typeof source !== 'object') return null
  if (source.id !== undefined && source.id !== null) return numeric(source.id)
  const deviceid = numeric(source.deviceid)
  if (deviceid !== null && deviceid !== 0) return deviceid
  return numeric(source.sourceid)
}

export const master_for_source = (state, source = null) => {
  const id = source_id(source)
  if (id === null) return core_master(state)
  return master_of_device(state, id) ?? core_master(state)
}

export const is_core_master = (state, master = null) => {
  const core = core_master_raw(state)
  if (core === null) return true
  const resolved = resolve_master(state, master)
  return resolved === null || resolved === core
}

export const device_record = (state, id) => {
  const numeric_id = numeric(id)
  if (numeric_id === null) return null
  return state?.input?.devices?.find((entry) => entry.id === numeric_id) ?? null
}

const pair_for_pointer_id = (masters, id) => {
  for (const master of masters.values()) if (master.pointerId === id) return master
  return null
}

const pair_for_keyboard_id = (masters, id) => {
  for (const master of masters.values()) if (master.keyboardId === id) return master
  return null
}

const resolve_typed_master = (state, id, type) => {
  bind_state_aliases(state)
  const masters = masters_map(state)
  if (masters === null) return null
  const numeric_id = numeric(typeof id === 'object' && id !== null ? id.id : id)
  if (numeric_id === null) return null
  const direct = type === 'pointer'
    ? pair_for_pointer_id(masters, numeric_id)
    : pair_for_keyboard_id(masters, numeric_id)
  if (direct !== null) return direct
  const device = device_record(state, numeric_id)
  if (device === null || device.type !== type) return null
  if (device.use === 'master') {
    return type === 'pointer'
      ? pair_for_pointer_id(masters, device.id)
      : pair_for_keyboard_id(masters, device.id)
  }
  const attachment = numeric(device.attachment ?? 0)
  if (attachment === null || attachment === 0) return null
  return type === 'pointer'
    ? pair_for_pointer_id(masters, attachment)
    : pair_for_keyboard_id(masters, attachment)
}

export const master_for_pointer = (state, id) => resolve_typed_master(state, id, 'pointer')

export const master_for_keyboard = (state, id) => resolve_typed_master(state, id, 'keyboard')

export const master_for_type = (state, id, type) =>
  type === 'keyboard' ? master_for_keyboard(state, id) : master_for_pointer(state, id)

export const master_pointer_id = (state, master = null) => {
  const resolved = resolve_master(state, master)
  if (resolved?.pointerId !== undefined) return resolved.pointerId
  return state?.input?.core?.pointer ?? 2
}

export const master_keyboard_id = (state, master = null) => {
  const resolved = resolve_master(state, master)
  if (resolved?.keyboardId !== undefined) return resolved.keyboardId
  return state?.input?.core?.keyboard ?? 3
}

export const attached_source_id = (state, master, type) => {
  const master_id = type === 'keyboard' ? master_keyboard_id(state, master) : master_pointer_id(state, master)
  const devices = state?.input?.devices ?? []
  const slave = devices.find((device) =>
    device.use === 'slave' && device.type === type && (device.attachment ?? 0) === master_id)
  if (slave !== undefined) return slave.id
  if (is_core_master(state, master)) return type === 'keyboard' ? 5 : 4
  return 0
}

export const client_pointer_id = (state, client = null) => {
  const table = state?.clientPointer
  const configured = table instanceof Map && client !== null && client !== undefined
    ? numeric(table.get(client.id))
    : null
  if (configured !== null && master_for_pointer(state, configured) !== null) return configured
  return master_pointer_id(state)
}

export const client_pointer_master = (state, client = null) => {
  const id = client_pointer_id(state, client)
  return master_for_pointer(state, id) ?? core_master(state)
}
