// focus — core and XI2 FocusIn/FocusOut for a focus move, unmapping and grabs.

import { test, assert } from 'test:runner'
import { CORE, EVENT_MASK, FOCUS, NOTIFY_DETAIL, NOTIFY_MODE } from 'rt:x11/server/protocol/opcodes.js'
import { XINPUT, XI2_EVENT_MASK } from 'rt:x11/server/protocol/xinput.js'
import {
  create_client,
  named_body,
  open_client,
  open_ext_client,
  request,
  send,
  u16,
  u32,
} from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const observer = (state) => {
  const client = create_client(state, 0, 'observer')
  client.setupDone = true
  return client
}

const window_body = (id, parent) => [
  ...u32(id), ...u32(parent), ...u16(0), ...u16(0), ...u16(10), ...u16(10),
  ...u16(0), ...u16(1), ...u32(0), ...u32(0),
]

const create_window = (state, client, id, parent) =>
  send(state, client, request(CORE.CreateWindow, 0, window_body(id, parent)))

const map_window = (state, client, id) => send(state, client, request(CORE.MapWindow, 0, [...u32(id)]))
const unmap_window = (state, client, id) => send(state, client, request(CORE.UnmapWindow, 0, [...u32(id)]))

const select_focus = (state, client, id) =>
  send(state, client, request(CORE.ChangeWindowAttributes, 0,
    [...u32(id), ...u32(2048), ...u32(EVENT_MASK.FocusChange)]))

const set_focus = (state, client, focus, revertTo = 0) =>
  send(state, client, request(CORE.SetInputFocus, revertTo, [...u32(focus), ...u32(0)]))

const core_focus = (client) => {
  const events = client.out.map((bytes) => ({
    type: bytes[0], detail: bytes[1], mode: bytes[8], window: view_of(bytes).getUint32(4, true),
  }))
  client.out = []
  return events
}

const extension_major = (state, client) =>
  send(state, client, request(CORE.QueryExtension, 0, named_body('XInputExtension'))).bytes[9]

const select_xi = (state, client, major, window, words) =>
  send(state, client, request(major, XINPUT.XISelectEvents,
    [...u32(window), ...u16(1), ...u16(0), ...u16(3), ...u16(1), ...u32(words)]))

const xi_events = (client) => {
  const events = client.out.map((bytes) => {
    const view = view_of(bytes)
    return {
      length: bytes.length,
      type: bytes[0],
      evtype: view.getUint16(8, true),
      deviceid: view.getUint16(10, true),
      time: view.getUint32(12, true),
      sourceid: view.getUint16(16, true),
      mode: bytes[18],
      detail: bytes[19],
      root: view.getUint32(20, true),
      event: view.getUint32(24, true),
      child: view.getUint32(28, true),
      sameScreen: bytes[48],
      focus: bytes[49],
      buttonsLen: view.getUint16(50, true),
      declared: view.getUint32(4, true),
    }
  })
  client.out = []
  return events
}

const setup_tree = () => {
  const { state, client } = open_client()
  const top = client.base | 1
  const child = client.base | 2
  create_window(state, client, top, state.screen.root)
  create_window(state, client, child, top)
  map_window(state, client, top)
  map_window(state, client, child)
  return { state, client, top, child }
}

await test('moving focus between a window and its child uses Inferior/Ancestor/Virtual', () => {
  const { state, client, top, child } = setup_tree()
  const seen = observer(state)
  select_focus(state, seen, top)
  select_focus(state, seen, child)

  set_focus(state, client, top)
  core_focus(seen)
  set_focus(state, client, child)
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Inferior, mode: NOTIFY_MODE.Normal, window: top },
    { type: 9, detail: NOTIFY_DETAIL.Ancestor, mode: NOTIFY_MODE.Normal, window: child },
  ], 'focus down the tree: FocusOut Inferior on the parent, FocusIn Ancestor on the child')

  set_focus(state, client, top)
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Ancestor, mode: NOTIFY_MODE.Normal, window: child },
    { type: 9, detail: NOTIFY_DETAIL.Inferior, mode: NOTIFY_MODE.Normal, window: top },
  ], 'focus up the tree: FocusOut Ancestor on the child, FocusIn Inferior on the parent')
})

await test('windows that did not select FocusChange receive nothing', () => {
  const { state, client, top, child } = setup_tree()
  const outsider = client.base | 3
  create_window(state, client, outsider, state.screen.root)
  map_window(state, client, outsider)
  const seen = observer(state)
  select_focus(state, seen, top)

  set_focus(state, client, top)
  core_focus(seen)
  set_focus(state, client, child)
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Inferior, mode: NOTIFY_MODE.Normal, window: top },
  ], 'the unselected child never sees its FocusIn')
  assert.equal(state.input.keyboard.focus, child, 'the focus itself still moved')
})

await test('XI2 FocusIn/FocusOut carry the XIEnterEvent layout', () => {
  const { state, client } = open_ext_client()
  const major = extension_major(state, client)
  const seen = observer(state)
  const window = client.base | 1
  create_window(state, client, window, state.screen.root)
  map_window(state, client, window)
  select_xi(state, seen, major, window, XI2_EVENT_MASK.FocusIn | XI2_EVENT_MASK.FocusOut)

  set_focus(state, client, window)
  const [focused] = xi_events(seen)
  assert.equal(focused.length, 76, 'one XIEnterEvent with one button word')
  assert.equal(focused.type, 35, 'GenericEvent')
  assert.equal(focused.evtype, 9, 'XI_FocusIn')
  assert.equal(focused.deviceid, 3, 'master keyboard')
  assert.equal(focused.sourceid, 5, 'slave keyboard')
  assert.equal(focused.time, state.time >>> 0, 'server time')
  assert.equal(focused.mode, NOTIFY_MODE.Normal, 'mode Normal')
  assert.equal(focused.detail, NOTIFY_DETAIL.Nonlinear, 'focus moved from PointerRoot')
  assert.equal(focused.root, state.screen.root, 'root window')
  assert.equal(focused.event, window, 'event window')
  assert.equal(focused.child, 0, 'no child')
  assert.equal(focused.sameScreen, 1, 'same screen')
  assert.equal(focused.focus, 1, 'focus is True for FocusIn')
  assert.equal(focused.buttonsLen, 1, 'one button word follows the modifier block')
  assert.equal(focused.declared, (focused.length - 32) / 4, 'length field covers the payload')

  set_focus(state, client, FOCUS.None)
  const [unfocused] = xi_events(seen)
  assert.equal(unfocused.evtype, 10, 'XI_FocusOut')
  assert.equal(unfocused.focus, 0, 'focus is False for FocusOut')
  assert.equal(unfocused.detail, NOTIFY_DETAIL.Nonlinear, 'leaving a window for None')
})

await test('XI_SetFocus shares the core notification path', () => {
  const { state, client } = open_ext_client()
  const major = extension_major(state, client)
  const seen = observer(state)
  const window = client.base | 1
  create_window(state, client, window, state.screen.root)
  map_window(state, client, window)
  select_focus(state, seen, window)
  send(state, client, request(major, XINPUT.XISetFocus, [...u32(window), ...u32(0), ...u16(3), ...u16(0)]))
  assert.equal(state.input.keyboard.focus, window, 'XI_SetFocus moves the keyboard focus')
  assert.deepEqual(core_focus(seen), [
    { type: 9, detail: NOTIFY_DETAIL.Nonlinear, mode: NOTIFY_MODE.Normal, window },
  ], 'the same FocusIn the core request produces')
  const reply = send(state, client, request(major, XINPUT.XIGetFocus, [...u16(3), ...u16(0)])).bytes
  assert.equal(view_of(reply).getUint32(8, true), window, 'XI_GetFocus reads it back')
})

await test('unmapping the focused window reverts to PointerRoot and to None', () => {
  const { state, client, top } = setup_tree()
  const seen = observer(state)
  select_focus(state, seen, top)
  select_focus(state, seen, state.screen.root)

  set_focus(state, client, top, 1)
  core_focus(seen)
  unmap_window(state, client, top)
  assert.equal(state.input.keyboard.focus, FOCUS.PointerRoot, 'revertTo PointerRoot')
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Nonlinear, mode: NOTIFY_MODE.Normal, window: top },
    { type: 10, detail: NOTIFY_DETAIL.NonlinearVirtual, mode: NOTIFY_MODE.Normal, window: state.screen.root },
    { type: 9, detail: NOTIFY_DETAIL.PointerRoot, mode: NOTIFY_MODE.Normal, window: state.screen.root },
  ], 'FocusOut on the window and its ancestors, FocusIn PointerRoot on the root')

  map_window(state, client, top)
  set_focus(state, client, top, 0)
  core_focus(seen)
  unmap_window(state, client, top)
  assert.equal(state.input.keyboard.focus, FOCUS.None, 'revertTo None')
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Nonlinear, mode: NOTIFY_MODE.Normal, window: top },
    { type: 10, detail: NOTIFY_DETAIL.NonlinearVirtual, mode: NOTIFY_MODE.Normal, window: state.screen.root },
    { type: 9, detail: NOTIFY_DETAIL.None, mode: NOTIFY_MODE.Normal, window: state.screen.root },
  ], 'FocusIn None on the root')
})

await test('destroying the focused window applies revertTo before the subtree disappears', () => {
  const { state, client, top } = setup_tree()
  const seen = observer(state)
  select_focus(state, seen, top)
  select_focus(state, seen, state.screen.root)
  set_focus(state, client, top, 1)
  core_focus(seen)
  send(state, client, request(CORE.DestroyWindow, 0, [...u32(top)]))
  assert.equal(state.input.keyboard.focus, FOCUS.PointerRoot, 'the focus left the destroyed window')
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Nonlinear, mode: NOTIFY_MODE.Normal, window: top },
    { type: 10, detail: NOTIFY_DETAIL.NonlinearVirtual, mode: NOTIFY_MODE.Normal, window: state.screen.root },
    { type: 9, detail: NOTIFY_DETAIL.PointerRoot, mode: NOTIFY_MODE.Normal, window: state.screen.root },
  ], 'the FocusOut pair still names the window being destroyed')
})

await test('unmapping an ancestor of the focused window reverts to the nearest viewable window', () => {
  const { state, client, top, child } = setup_tree()
  const seen = observer(state)
  select_focus(state, seen, child)
  set_focus(state, client, child, 2)
  core_focus(seen)
  unmap_window(state, client, top)
  assert.equal(state.input.keyboard.focus, state.screen.root, 'the root is the nearest viewable ancestor')
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Ancestor, mode: NOTIFY_MODE.Normal, window: child },
  ], 'the focus window learns that its ancestor lost the focus')
})

await test('an active keyboard grab emits WhileGrabbed and Ungrab focus events', () => {
  const { state, client, top } = setup_tree()
  const seen = observer(state)
  select_focus(state, seen, top)
  set_focus(state, client, top)
  core_focus(seen)

  const grabber = observer(state)
  const reply = send(state, grabber, request(CORE.GrabKeyboard, 0,
    [...u32(state.screen.root), ...u32(0), 1, 1, 0, 0])).bytes
  assert.equal(reply[1], 0, 'the grab is installed')
  assert.deepEqual(core_focus(seen), [
    { type: 10, detail: NOTIFY_DETAIL.Ancestor, mode: NOTIFY_MODE.WhileGrabbed, window: top },
  ], 'FocusOut with mode WhileGrabbed when the grab begins')

  send(state, grabber, request(CORE.UngrabKeyboard, 0, [...u32(0)]))
  assert.deepEqual(core_focus(seen), [
    { type: 9, detail: NOTIFY_DETAIL.Ancestor, mode: NOTIFY_MODE.Ungrab, window: top },
    { type: 9, detail: NOTIFY_DETAIL.Nonlinear, mode: NOTIFY_MODE.Normal, window: top },
  ], 'FocusIn Ungrab followed by the regular FocusIn')
})

await test('a window with no XI2 selection receives no XI focus event', () => {
  const { state, client } = open_ext_client()
  const major = extension_major(state, client)
  const seen = observer(state)
  const window = client.base | 1
  const other = client.base | 2
  create_window(state, client, window, state.screen.root)
  create_window(state, client, other, state.screen.root)
  map_window(state, client, window)
  select_xi(state, seen, major, other, XI2_EVENT_MASK.FocusIn | XI2_EVENT_MASK.FocusOut)
  set_focus(state, client, window)
  assert.deepEqual(xi_events(seen), [], 'the selection was on another window')
})
