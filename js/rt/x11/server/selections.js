// selections — current owner of each selection atom, including the server's
// own ownership of a Wayland selection.

import { EVENT } from './protocol/opcodes.js'
import { next_id } from './resources.js'
import { create_window, root_window } from './windows.js'

export const create_selections = () => new Map()

export const set_owner = (state, selection, owner, time) => {
  if (owner === 0) state.selections.delete(selection)
  else state.selections.set(selection, { owner, time })
}

export const get_owner = (state, selection) => state.selections.get(selection) ?? null

export const clear_owner_of = (state, windowId) => {
  const lost = []
  for (const [atom, record] of state.selections) {
    if (record.owner === windowId) {
      state.selections.delete(atom)
      lost.push(atom)
    }
  }
  return lost
}

// --- local ownership ---------------------------------------------------------
//
// When the server owns a selection (a Wayland client pasted into the X world),
// core/selection.js still answers ConvertSelection by asking the owner "client"
// for the data. The local client below is that owner: its output queue is empty
// because `push` hands every inbound event to the data bridge instead of a
// socket. That keeps the whole X selection protocol path unchanged.

const local_window = (state, client) =>
  create_window(state, client, root_window(state), next_id(client), {
    x: 0,
    y: 0,
    width: 1,
    height: 1,
    borderWidth: 0,
    depth: 24,
    windowClass: 1,
    visual: state.screen.rootVisual,
    attributes: {},
  })

const local_client_of = (state) => {
  if (state.localSelectionClient !== undefined) return state.localSelectionClient
  const id = state.nextClientId === 0 ? 1 : state.nextClientId
  state.nextClientId = id + 1
  const out = []
  out.push = (...events) => {
    for (const event of events) state.localSelectionHandler?.(state, event)
    return out.length
  }
  const client = {
    id,
    fd: -1,
    peer: 'server-selection',
    base: state.nextClientBase * id,
    mask: 0x1fffff,
    shift: 0,
    next: 0,
    sequence: 0,
    little: true,
    setupDone: true,
    maxRequestWords: 65535,
    bigRequests: false,
    input: new Uint8Array(0),
    out,
    outFds: [],
    fds: [],
    pending: new Uint8Array(0),
    closed: false,
    authName: '',
  }
  state.clients.push(client)
  state.localSelectionClient = client
  return client
}

const ensure_local_window = (state) => {
  if (state.localSelectionWindow !== undefined) return state.localSelectionWindow
  const client = local_client_of(state)
  const window = local_window(state, client)
  const parent = root_window(state)
  parent.children = parent.children.filter((id) => id !== window.id)
  state.localSelectionWindow = window
  return window
}

/** The window the server uses as a selection requestor. */
export const requestor_window = (state) => ensure_local_window(state)

/** The window the server presents as owner of a local selection. */
export const local_owner_window = (state) => ensure_local_window(state)

export const is_local_owner = (state, selection) =>
  state.localSelectionWindow !== undefined && get_owner(state, selection)?.owner === state.localSelectionWindow.id

/**
 * Make the server the owner of `selection` and route the resulting
 * SelectionRequest / SelectionClear events to `handler(state, event)`.
 */
export const install_local_owner = (state, selection, time, handler) => {
  state.localSelectionHandler = handler
  const window = ensure_local_window(state)
  set_owner(state, selection, window.id, time)
  return window.id
}

export const clear_local_owner = (state, selection, time) => {
  if (is_local_owner(state, selection)) set_owner(state, selection, 0, time)
}

const u32 = (view, offset) => view.getUint32(offset, true)

/** Decode the server's own copy of an event addressed to the local client. */
export const decode_local_event = (bytes) => {
  if (bytes === null || bytes === undefined || bytes.byteLength < 32) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const type = view.getUint8(0)
  if (type === EVENT.SelectionRequest) {
    return {
      kind: 'request',
      time: u32(view, 4),
      owner: u32(view, 8),
      requestor: u32(view, 12),
      selection: u32(view, 16),
      target: u32(view, 20),
      property: u32(view, 24),
    }
  }
  if (type === EVENT.SelectionClear) {
    return { kind: 'clear', time: u32(view, 4), owner: u32(view, 8), selection: u32(view, 12) }
  }
  if (type === EVENT.SelectionNotify) {
    return {
      kind: 'notify',
      time: u32(view, 4),
      requestor: u32(view, 8),
      selection: u32(view, 12),
      target: u32(view, 16),
      property: u32(view, 20),
    }
  }
  return null
}
