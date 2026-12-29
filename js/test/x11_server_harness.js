// A consumer-free harness for the generic server: state, client setup and
// request framing with no compositor or input device behind it.

import {
  CORE_HANDLERS,
  create_client,
  create_dispatch,
  create_server,
  make_ctx,
  take_output,
} from 'rt:x11/server'
import { create_state, PIXMAP_FORMATS, screen_setup } from 'rt:x11/server/state.js'
import { free_client_resources } from 'rt:x11/server/resources.js'
import { create_grabs } from 'rt:x11/server/grabs.js'
import { install_extensions } from 'rt:x11/server/extensions.js'
import { MODULES } from 'rt:x11/server/ext/index.js'

const { receive, close_client } = create_server({
  dispatch: create_dispatch({ core: CORE_HANDLERS, make_ctx }),
  screen: screen_setup,
  pixmap_formats: PIXMAP_FORMATS,
  accept_setup: () => true,
  free_client_resources,
})

export { create_client, close_client, receive, take_output }

export const u16 = (value) => [value & 0xff, (value >>> 8) & 0xff]
export const u32 = (value) => [
  value & 0xff,
  (value >>> 8) & 0xff,
  (value >>> 16) & 0xff,
  (value >>> 24) & 0xff,
]
export const i16 = (value) => u16(value & 0xffff)

const pad_to_word = (bytes) => {
  const out = [...bytes]
  while (out.length % 4 !== 0) out.push(0)
  return out
}

export const request = (opcode, data, body = []) => {
  const bytes = Uint8Array.from(pad_to_word([opcode, data, ...u16(0), ...body]))
  new DataView(bytes.buffer).setUint16(2, bytes.length / 4, true)
  return bytes
}

export const setup_request = () =>
  Uint8Array.from([0x6c, 0, ...u16(11), ...u16(0), ...u16(0), ...u16(0), ...u16(0)])

const noop = () => null

const test_input = (screen) => ({
  pointer: { x: Math.floor(screen.width / 2), y: Math.floor(screen.height / 2), buttons: 0, child: 0 },
  keyboard: {
    focus: 1,
    revertTo: 0,
    keycode: 0,
    shift: false, lock: false, control: false,
    mod1: false, mod2: false, mod3: false, mod4: false, mod5: false,
    latchedMods: 0,
    lockedMods: 0,
    group: 0,
    lockedGroup: 0,
    repeatDelay: 660,
    repeatInterval: 40,
    repeatRate: 25,
    repeatEnabled: true,
    leds: 0,
  },
  keysDown: new Set(),
  repeatTimers: new Map(),
  grabs: create_grabs(),
  devices: [
    { id: 2, name: 'Virtual core pointer', use: 'master', type: 'pointer', attachment: 0, enabled: true, buttons: 5, axes: 2, scroll: true },
    { id: 3, name: 'Virtual core keyboard', use: 'master', type: 'keyboard', attachment: 0, enabled: true },
    { id: 4, name: 'test pointer', use: 'slave', type: 'pointer', attachment: 2, enabled: true, buttons: 5, axes: 2, scroll: true },
    { id: 5, name: 'test keyboard', use: 'slave', type: 'keyboard', attachment: 3, enabled: true },
  ],
  evdev: [],
})

const neutral_mods = () => ({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })

const test_ext = () => ({
  dri3: { load_shim: () => Promise.resolve(null), read_gpu: () => Promise.resolve(null), free_gpu: () => null },
  glyphs: { ensure_atlas: noop, glyph_rect: noop, release_glyph: noop, upload_glyph: noop },
  input: {
    device_by_id: test_device_by_id,
    key: noop,
    keyboard_mods: neutral_mods,
    keyboard_state: () => ({
      mods: 0, baseMods: 0, latchedMods: 0, lockedMods: 0, group: 0, lockedGroup: 0,
      baseGroup: 0, latchedGroup: 0, compatState: 0, grabMods: 0, compatGrabMods: 0,
      lookupMods: 0, compatLookupMods: 0, ptrBtnState: 0,
    }),
    motion: noop,
    button: noop,
    pointer_window: () => null,
    set_focus: (state, focus) => { state.input.keyboard.focus = focus },
    set_repeat: noop,
    sync_pointer_cursor: noop,
    warp: (state, x, y) => { state.input.pointer.x = x; state.input.pointer.y = y },
  },
  randr: { outputs: () => null },
  shm: { load: () => Promise.resolve(null) },
  vblank: { current_msc: () => 0, vblank_ust: (_state, msc) => msc * 1000 },
})

export const test_hooks = (overrides = {}) => ({
  create_input: test_input,
  drawables: {
    drawable_destroy: noop,
    drawable_image: noop,
    expose_area: noop,
    mark_painted: noop,
    notify_exposed: noop,
    notify_mapped: noop,
    window_background: noop,
  },
  render: {
    copy: noop,
    fill: noop,
    image: noop,
    mask: noop,
    paint_arcs: noop,
    paint_lines: noop,
    paint_points: noop,
    paint_poly: noop,
    paint_rects: noop,
    paint_text8: noop,
    queue_readback: noop,
    renderer_of: noop,
    triangles: noop,
  },
  input: {
    allow_events: noop,
    keyboard_control: () => ({}),
    set_focus: (state, focus) => { state.input.keyboard.focus = focus },
    set_leds: (state, leds) => { state.input.keyboard.leds = leds },
    state_mask: () => 0,
    sync_pointer_cursor: noop,
    warp: (state, x, y) => { state.input.pointer.x = x; state.input.pointer.y = y },
  },
  present: {
    notify_configure: noop,
    notify_msc: noop,
    present: noop,
    queue_present: noop,
    select_input: noop,
  },
  cursor: { cursor_from_pixmaps: noop, hide_cursor: noop, set_cursor: noop, show_cursor: noop },
  ext: test_ext(),
  ...overrides,
})

const test_device_by_id = (state, id) => state.input.devices.find((device) => device.id === id) ?? null

export const test_state = (options = {}) =>
  create_state({ ...options, hooks: test_hooks(options.hooks) })

export const open_client = () => {
  const state = test_state({ config: { noauth: true } })
  const client = create_client(state, 0, 'test')
  receive(state, client, setup_request())
  const setup = take_output(client)
  return { state, client, setup }
}

export const open_ext_client = () => {
  const state = test_state({ config: { noauth: true } })
  install_extensions(state, { modules: MODULES })
  const client = create_client(state, 0, 'test')
  receive(state, client, setup_request())
  const setup = take_output(client)
  return { state, client, setup }
}

export const send = (state, client, packet) => {
  receive(state, client, packet)
  return take_output(client)
}

export const named_body = (name) => {
  const bytes = [...new TextEncoder().encode(name)]
  return [...u16(bytes.length), ...u16(0), ...bytes]
}
