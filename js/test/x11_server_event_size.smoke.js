// event-size — a client parses our stream by message length: any core event
// that is not exactly 32 bytes shifts every later message and wedges it.

import { test, assert } from 'test:runner'
import * as events from 'rt:x11/server/protocol/events.js'

const keys = new Array(31).fill(0)
const point = { time: 0, root: 1, event: 1, child: 0, rootX: 0, rootY: 0, eventX: 0, eventY: 0, state: 0 }

const BUILDERS = {
  key_event: () => events.key_event(2, 1, { ...point, keycode: 1 }),
  button_event: () => events.button_event(4, 1, { ...point, keycode: 1 }),
  motion_event: () => events.motion_event(1, point),
  enter_leave_event: () => events.enter_leave_event(7, 1, point),
  focus_event: () => events.focus_event(9, 1, { detail: 1, event: 1, mode: 0 }),
  keymap_event: () => events.keymap_event(keys),
  expose_event: () => events.expose_event(1, { window: 1, x: 0, y: 0, width: 1, height: 1, count: 0 }),
  graphics_expose_event: () => events.graphics_expose_event(1, { drawable: 1, x: 0, y: 0, width: 1, height: 1, minor: 0, count: 0, major: 62 }),
  no_expose_event: () => events.no_expose_event(1, { drawable: 1, minor: 0, major: 62 }),
  visibility_event: () => events.visibility_event(1, { window: 1, state: 0 }),
  create_notify_event: () => events.create_notify_event(1, { parent: 1, window: 1, x: 0, y: 0, width: 1, height: 1, border: 0 }),
  destroy_notify_event: () => events.destroy_notify_event(1, { event: 1, window: 1 }),
  unmap_notify_event: () => events.unmap_notify_event(1, { event: 1, window: 1 }),
  map_notify_event: () => events.map_notify_event(1, { event: 1, window: 1 }),
  map_request_event: () => events.map_request_event(1, { parent: 1, window: 1 }),
  reparent_notify_event: () => events.reparent_notify_event(1, { event: 1, window: 1, parent: 1, x: 0, y: 0 }),
  configure_notify_event: () => events.configure_notify_event(1, { event: 1, window: 1, x: 0, y: 0, width: 1, height: 1, border: 0 }),
  configure_request_event: () => events.configure_request_event(1, { parent: 1, window: 1, x: 0, y: 0, width: 1, height: 1, border: 0, valueMask: 0 }),
  gravity_notify_event: () => events.gravity_notify_event(1, { event: 1, window: 1, x: 0, y: 0 }),
  resize_request_event: () => events.resize_request_event(1, { window: 1, width: 1, height: 1 }),
  circulate_notify_event: () => events.circulate_notify_event(1, { event: 1, window: 1, place: 0 }),
  circulate_request_event: () => events.circulate_request_event(1, { parent: 1, window: 1, place: 0 }),
  property_notify_event: () => events.property_notify_event(1, { window: 1, atom: 1, time: 0 }),
  selection_clear_event: () => events.selection_clear_event(1, { time: 0, owner: 1, selection: 1 }),
  selection_request_event: () => events.selection_request_event(1, { time: 0, owner: 1, requestor: 1, selection: 1, target: 1, property: 0 }),
  selection_notify_event: () => events.selection_notify_event(1, { time: 0, requestor: 1, selection: 1, target: 1, property: 0 }),
  colormap_notify_event: () => events.colormap_notify_event(1, { window: 1, colormap: 1, isNew: true, state: 0 }),
  client_message_event: () => events.client_message_event(1, { window: 1, type: 1, format: 32, data: new Array(5).fill(0) }),
  client_message_event16: () => events.client_message_event(1, { window: 1, type: 1, format: 16, data: new Array(10).fill(0) }),
  client_message_event8: () => events.client_message_event(1, { window: 1, type: 1, format: 8, data: new Array(20).fill(0) }),
  mapping_notify_event: () => events.mapping_notify_event(1, { request: 0 }),
}

await test('every core event is exactly one 32-byte packet', () => {
  for (const [name, build] of Object.entries(BUILDERS)) {
    assert.equal(build().length, 32, name)
  }
})

await test('a generic event declares the payload bytes that follow its header', () => {
  const event = events.generic_event(1, { extension: 131, eventType: 4, body: (w) => w.u32(7).u32(9) })
  const view = new DataView(event.buffer, event.byteOffset, event.byteLength)
  assert.equal(event.length, 40)
  assert.equal(view.getUint32(4, true), 2)
})
