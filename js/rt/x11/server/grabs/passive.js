// passive grabs — display-global key and button grab arrays and matching.
// Overrides are matched against a master's device filters, but storage is not
// owned by any one master pair.

export const ANY_KEY = 0
export const ANY_BUTTON = 0
export const ANY_MODIFIER = 0x8000
const IGNORED_MODIFIERS = 0x02 | 0x10

export const create_passive = () => ({ keys: [], buttons: [] })

export const passive_of = (state) => {
  const input = state.input
  if (input.passive !== undefined && input.passive !== null) return input.passive
  if (input.grabs !== undefined && input.grabs !== null &&
    Array.isArray(input.grabs.keys) && Array.isArray(input.grabs.buttons)) return input.grabs
  const passive = create_passive()
  input.passive = passive
  return passive
}

export const record_of = (state, id) => {
  const record = state.resources.get(id)
  return record === undefined ? null : record
}

export const live = (grab) => grab.client.closed !== true

const same_modifiers = (grab, modifiers) =>
  grab.modifiers === ANY_MODIFIER ||
  (grab.modifiers & ~IGNORED_MODIFIERS) === (modifiers & ~IGNORED_MODIFIERS)

export const chain_of = (state, record) => {
  const chain = []
  let current = record
  while (current !== null && current !== undefined) {
    chain.push(current)
    current = current.parent === 0 ? null : record_of(state, current.parent)
  }
  return chain
}

export const grab_device_matches = (grab, device) => {
  if (grab.source !== 'xi2' || grab.deviceid === undefined || grab.deviceid === null || !device) return true
  if (grab.deviceid === 0) return true
  if (grab.deviceid === 1) return device.master === true
  return grab.deviceid === device.deviceid || grab.deviceid === device.sourceid
}

export const choose = (grabs, chain, code, anyCode, modifiers, device) => {
  let best = null
  let depth = Number.POSITIVE_INFINITY
  for (let index = 0; index < grabs.length; index++) {
    const grab = grabs[index]
    if (!live(grab)) continue
    if (grab.code !== anyCode && grab.code !== code) continue
    if (!same_modifiers(grab, modifiers)) continue
    if (!grab_device_matches(grab, device)) continue
    const found = chain.findIndex((record) => record.id === grab.window)
    if (found === -1) continue
    if (found < depth || (found === depth && best !== null)) {
      best = grab
      depth = found
    }
  }
  return best
}

export const grab_key = (state, grab, passive = passive_of(state)) => {
  const record = record_of(state, grab.window)
  if (record === null || record.type !== 'window') return false
  const existing = passive.keys.findIndex((other) =>
    other.client === grab.client && other.window === grab.window &&
    other.code === grab.code && other.modifiers === grab.modifiers)
  if (existing === -1) passive.keys.push(grab)
  else passive.keys[existing] = grab
  return true
}

const ungrab_device_matches = (grab, deviceid) =>
  deviceid === undefined || deviceid === 0 || grab.source !== 'xi2' || grab.deviceid === undefined ||
  grab.deviceid === deviceid

export const ungrab_key = (state, { client, window, code, modifiers, deviceid }, passive = passive_of(state)) => {
  passive.keys = passive.keys.filter((grab) =>
    !(grab.client === client && (window === 0 || grab.window === window) &&
      (code === ANY_KEY || grab.code === code) &&
      (modifiers === ANY_MODIFIER || grab.modifiers === modifiers) &&
      ungrab_device_matches(grab, deviceid)))
}

export const grab_button = (state, grab, passive = passive_of(state)) => {
  const record = record_of(state, grab.window)
  if (record === null || record.type !== 'window') return false
  const existing = passive.buttons.findIndex((other) =>
    other.client === grab.client && other.window === grab.window &&
    other.code === grab.code && other.modifiers === grab.modifiers)
  if (existing === -1) passive.buttons.push(grab)
  else passive.buttons[existing] = grab
  return true
}

export const ungrab_button = (state, { client, window, code, modifiers, deviceid }, passive = passive_of(state)) => {
  passive.buttons = passive.buttons.filter((grab) =>
    !(grab.client === client && (window === 0 || grab.window === window) &&
      (code === ANY_BUTTON || grab.code === code) &&
      (modifiers === ANY_MODIFIER || grab.modifiers === modifiers) &&
      ungrab_device_matches(grab, deviceid)))
}

export const release_client_grabs = (state, client, passive = passive_of(state)) => {
  passive.keys = passive.keys.filter((grab) => grab.client !== client)
  passive.buttons = passive.buttons.filter((grab) => grab.client !== client)
}
