// events — mask matching, structure notifications and event delivery.

import { EVENT_MASK } from './protocol/opcodes.js'
import {
  circulate_notify_event,
  colormap_notify_event,
  configure_notify_event,
  create_notify_event,
  destroy_notify_event,
  map_notify_event,
  map_request_event,
  property_notify_event,
  reparent_notify_event,
  unmap_notify_event,
} from './protocol/events.js'

export const client_mask = (window, client) => window?.attributes?.eventMasks?.get(client.id) ?? 0

const dispatch_masked = (state, window, mask, build) => {
  if (window === undefined || window === null) return 0
  let sent = 0
  for (const client of state.clients) {
    if (client.closed) continue
    if ((client_mask(window, client) & mask) === 0) continue
    client.out.push(build(client, client.sequence & 0xffff))
    sent += 1
  }
  return sent
}

export const deliver_masked = (state, window, mask, build) => dispatch_masked(state, window, mask, build)

export const deliver_to_client = (client, bytes) => {
  if (!client.closed) client.out.push(bytes)
}

const parent_of = (state, window) => (window.parent === 0 ? null : state.resources.get(window.parent))

const structure = (state, window, build, options = {}) => {
  const { substructure = true } = options
  dispatch_masked(state, window, EVENT_MASK.StructureNotify, (client, seq) => build(window.id, client, seq))
  if (!substructure) return
  const parent = parent_of(state, window)
  if (parent !== null) {
    dispatch_masked(state, parent, EVENT_MASK.SubstructureNotify, (client, seq) => build(parent.id, client, seq))
  }
}

export const notify_create = (state, parent, window) =>
  dispatch_masked(state, parent, EVENT_MASK.SubstructureNotify, (client, seq) =>
    create_notify_event(seq, { parent: parent.id, window: window.id, x: window.x, y: window.y, width: window.width, height: window.height, border: window.borderWidth, overrideRedirect: window.attributes.overrideRedirect }, client.little))

export const notify_destroy = (state, window) =>
  structure(state, window, (event, client, seq) => destroy_notify_event(seq, { event, window: window.id }, client.little))

export const notify_map = (state, window) =>
  structure(state, window, (event, client, seq) => map_notify_event(seq, { event, window: window.id, overrideRedirect: window.attributes.overrideRedirect }, client.little), { substructure: !window.attributes.overrideRedirect })

export const notify_unmap = (state, window) =>
  structure(state, window, (event, client, seq) => unmap_notify_event(seq, { event, window: window.id }, client.little), { substructure: !window.attributes.overrideRedirect })

export const notify_configure = (state, window) =>
  structure(state, window, (event, client, seq) => configure_notify_event(seq, {
    event,
    window: window.id,
    aboveSibling: 0,
    x: window.x,
    y: window.y,
    width: window.width,
    height: window.height,
    border: window.borderWidth,
    overrideRedirect: window.attributes.overrideRedirect,
  }, client.little))

export const notify_reparent = (state, window, oldParent) => {
  structure(state, window, (event, client, seq) => reparent_notify_event(seq, {
    event,
    window: window.id,
    parent: window.parent,
    x: window.x,
    y: window.y,
    overrideRedirect: window.attributes.overrideRedirect,
  }, client.little))
  if (oldParent !== null) {
    dispatch_masked(state, oldParent, EVENT_MASK.SubstructureNotify, (client, seq) =>
      reparent_notify_event(seq, { event: oldParent.id, window: window.id, parent: window.parent, x: window.x, y: window.y, overrideRedirect: window.attributes.overrideRedirect }, client.little))
  }
}

export const notify_circulate = (state, window, place) =>
  structure(state, window, (event, client, seq) => circulate_notify_event(seq, { event, window: window.id, place }, client.little))

export const notify_property = (state, window, atom, time, deleted) =>
  dispatch_masked(state, window, EVENT_MASK.PropertyChange, (client, seq) =>
    property_notify_event(seq, { window: window.id, atom, time, deleted }, client.little))

/** Describe a MapRequest for a window-manager client. */
export const request_map = (state, window) => {
  const parent = parent_of(state, window)
  if (parent === null) return
  dispatch_masked(state, parent, EVENT_MASK.SubstructureRedirect, (client, seq) =>
    map_request_event(seq, { parent: parent.id, window: window.id }, client.little))
}

export const notify_colormap = (state, window, colormap, isNew, newState) =>
  dispatch_masked(state, window, EVENT_MASK.ColormapChange, (client, seq) =>
    colormap_notify_event(seq, { window: window.id, colormap, isNew, state: newState }, client.little))
