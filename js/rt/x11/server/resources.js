// resources — the X resource ID space and its type-checked lookup.

export const CLOSE_DOWN_MODE = Object.freeze({
  DestroyAll: 0,
  RetainPermanent: 1,
  RetainTemporary: 2,
})

const TYPE_CHECKS = {
  window: (record) => record.type === 'window',
  pixmap: (record) => record.type === 'pixmap',
  drawable: (record) => record.type === 'window' || record.type === 'pixmap',
  gc: (record) => record.type === 'gc',
  colormap: (record) => record.type === 'colormap',
  cursor: (record) => record.type === 'cursor',
  font: (record) => record.type === 'font',
  picture: (record) => record.type === 'picture',
  glyphset: (record) => record.type === 'glyphset',
  region: (record) => record.type === 'region',
  damage: (record) => record.type === 'damage',
  fence: (record) => record.type === 'fence',
  counter: (record) => record.type === 'counter',
  alarm: (record) => record.type === 'alarm',
  segment: (record) => record.type === 'segment',
}

export const client_owns = (client, id) =>
  id !== 0 && ((id & ~client.mask) >>> 0) === (client.base >>> 0)

export const get_resource = (state, id) => state.resources.get(id) ?? null

export const get_typed = (state, id, type) => {
  const record = state.resources.get(id)
  if (record === undefined || record === null) return null
  const check = TYPE_CHECKS[type]
  return check === undefined || check(record) ? record : null
}

export const next_id = (client) => {
  const id = client.base | (client.next << client.shift)
  client.next += 1
  return id
}

export const add_resource = (state, client, id, record, { steal = false } = {}) => {
  if (id === 0) return false
  if (!steal && state.resources.has(id)) return false
  record.id = id
  record.owner = client.id
  state.resources.set(id, record)
  return true
}

const retains = (mode) =>
  mode === CLOSE_DOWN_MODE.RetainPermanent || mode === CLOSE_DOWN_MODE.RetainTemporary


const owning_client = (state, record) =>
  state.clients.find((client) => client.id === record.owner) ?? null

const retained_on_close = (state, record) => {
  const owner = owning_client(state, record)
  return owner !== null && owner.closed === true && retains(owner.closeDownMode)
}

const forget_background = (state, record) => {
  if (record.type !== 'pixmap') return
  for (const other of state.resources.values()) {
    if (other.type !== 'window') continue
    if (other.attributes?.backgroundPixmap === record.id) other.attributes.backgroundPixmap = 0
    if (other.backgroundState?.pixmap !== record.id) continue
    other.backgroundSource = null
    other.backgroundState = { pixmap: 0, pixel: other.attributes?.backgroundPixel ?? 0 }
  }
}

/**
 * Free one resource. Window destruction is recursive in `windows.js`; everything
 * else is a map delete plus an optional backend release hook. Resources whose
 * owner closed with RetainPermanent/RetainTemporary are unowned, not freed.
 */
const clear_selections = (state, match) => {
  const selections = state.xiSelections
  if (selections === undefined) return
  for (const key of [...selections.keys()]) if (match(key)) selections.delete(key)
}

const clear_window_selections = (state, windowId) => {
  const suffix = `:${windowId}`
  clear_selections(state, (key) => key.endsWith(suffix))
}

const clear_client_selections = (state, clientId) => {
  const prefix = `${clientId}:`
  clear_selections(state, (key) => key.startsWith(prefix))
}

export const free_resource = (state, id, on_free = null) => {
  const record = state.resources.get(id)
  if (record === undefined) return false
  if (retained_on_close(state, record)) {
    record.owner = 0
    return true
  }
  state.resources.delete(id)
  if (record.type === 'window') clear_window_selections(state, id)
  if (on_free !== null) on_free(record)
  else if (typeof record.release === 'function') record.release()
  forget_background(state, record)
  return true
}

/** Free every resource owned by a client, for connection teardown. */
export const free_client_resources = (state, client, destroy_window) => {
  clear_client_selections(state, client.id)
  const owned = [...state.resources.values()].filter((record) => record.owner === client.id)
  if (retains(client.closeDownMode)) {
    for (const record of owned) record.owner = 0
    return
  }
  for (const record of owned) {
    if (record.type === 'window') destroy_window(state, record, true)
    else free_resource(state, record.id)
  }
}
