// rt:x11 — the pure wire surface: setup negotiation, request bytes, atom
// encoding and event/reply parsing. No socket and no shim is opened here.

import { test, assert } from 'test:runner'
import { socket_of } from 'rt:x11'
import {
  change_property_string,
  change_property_u32,
  client_message,
  concat,
  configure_window,
  create_gc,
  create_window,
  EVENT_MASK,
  intern_atom,
  map_window,
  packet_bytes,
  pad4,
  parse_event,
  parse_property,
  parse_setup,
  put_image,
  request_length,
  select_input,
  selection_owner,
  send_event,
  setup_request,
  u16_at,
  u32_at,
} from 'rt:x11/wire.js'

const text = (bytes) => new TextDecoder().decode(bytes)
const the_error = (error) => error
const failure_of = (fn) => Promise.resolve().then(fn).catch(the_error)

const setup_reply = ({ width = 1280, height = 800, depth = 24, vendor = 'jsrex', formats = 1, depths = [] } = {}) => {
  const name = new TextEncoder().encode(vendor)
  const screen = 40 + name.length + pad4(name.length) + formats * 8
  const depth_bytes = depths.reduce((sum, entry) => sum + 8 + entry.visuals.length * 24, 0)
  const bytes = new Uint8Array(screen + 40 + depth_bytes)
  const view = new DataView(bytes.buffer)
  bytes[0] = 1
  view.setUint16(2, 11, true)
  view.setUint32(12, 0x400000, true)
  view.setUint32(16, 0x1fffff, true)
  view.setUint16(24, name.length, true)
  view.setUint16(26, 65535, true)
  bytes[28] = 1
  bytes[29] = formats
  bytes.set(name, 40)
  view.setUint32(screen, 0x7b, true)
  view.setUint32(screen + 32, 0x21, true)
  view.setUint16(screen + 20, width, true)
  view.setUint16(screen + 22, height, true)
  bytes[screen + 38] = depth
  bytes[screen + 39] = depths.length
  let at = screen + 40
  for (const entry of depths) {
    bytes[at] = entry.depth
    view.setUint16(at + 2, entry.visuals.length, true)
    at += 8
    for (const visual of entry.visuals) {
      view.setUint32(at, visual.id, true)
      bytes[at + 4] = visual.class
      bytes[at + 5] = visual.bitsPerPixel ?? 32
      view.setUint16(at + 6, visual.colormapEntries ?? 256, true)
      view.setUint32(at + 8, visual.redMask ?? 0xff0000, true)
      view.setUint32(at + 12, visual.greenMask ?? 0xff00, true)
      view.setUint32(at + 16, visual.blueMask ?? 0xff, true)
      at += 24
    }
  }
  return bytes
}

const event_of = (type, values) => {
  const packet = new Uint8Array(32)
  packet[0] = type
  const view = new DataView(packet.buffer)
  for (const [offset, value] of values) view.setUint16(offset, value, true)
  return packet
}

await test('the setup request asks for protocol 11 and no auth', () => {
  const setup = setup_request()
  assert.equal(setup.length, 12)
  assert.equal(setup[0], 0x6c)
  assert.equal(u16_at(setup, 2), 11)
  assert.equal(u16_at(setup, 4), 0)
})

await test('parse_setup walks the vendor and format tables to the screen', () => {
  const parsed = parse_setup(setup_reply())
  assert.equal(parsed.id_base, 0x400000)
  assert.equal(parsed.id_mask, 0x1fffff)
  assert.equal(parsed.max_request, 65535)
  assert.equal(parsed.root, 0x7b)
  assert.equal(parsed.width, 1280)
  assert.equal(parsed.height, 800)
  assert.equal(parsed.depth, 24)
  assert.equal(parsed.visual, 0x21)
  assert.equal(parsed.screen, 0)
  assert.deepEqual(parsed.depths, [])
})

await test('parse_setup walks each depth visual table', async () => {
  const reply = setup_reply({
    depths: [
      { depth: 24, visuals: [{ id: 0x21, class: 4 }] },
      { depth: 32, visuals: [{ id: 0x23, class: 4 }] },
    ],
  })
  const parsed = parse_setup(reply)
  assert.deepEqual(parsed.depths.map((entry) => entry.depth), [24, 32])
  assert.deepEqual(parsed.depths[1].visuals[0], {
    id: 0x23,
    class: 4,
    bitsPerPixel: 32,
    colormapEntries: 256,
    redMask: 0xff0000,
    greenMask: 0xff00,
    blueMask: 0xff,
  })
  assert.match((await failure_of(() => parse_setup(reply.subarray(0, reply.length - 1)))).message, /truncated/)
})

await test('parse_setup rejects a failed or truncated handshake', async () => {
  const failed = setup_reply()
  failed[0] = 0
  assert.match((await failure_of(() => parse_setup(failed))).message, /rejected/)
  assert.match((await failure_of(() => parse_setup(Uint8Array.of(1, 0, 11, 0)))).message, /truncated/)
})

await test('a display name maps to its unix socket path', async () => {
  assert.equal(socket_of(':0'), '/tmp/.X11-unix/X0')
  assert.equal(socket_of('unix/:2'), '/tmp/.X11-unix/X2')
  assert.equal(socket_of(':1.0'), '/tmp/.X11-unix/X1')
  assert.equal(socket_of('/run/user/0/x11'), '/run/user/0/x11')
  assert.equal(socket_of(''), null)
  assert.match((await failure_of(() => socket_of('host:0'))).message, /not a local socket/)
})

await test('intern_atom writes the name length, bytes and padding', () => {
  const atom = intern_atom('MIT-SHM')
  assert.equal(atom[0], 16)
  assert.equal(u16_at(atom, 2), atom.length / 4)
  assert.equal(u16_at(atom, 4), 7)
  assert.equal(text(atom.subarray(8, 15)), 'MIT-SHM')
  assert.equal(pad4(7), 1)
  assert.equal(atom.length, 16)

  const aligned = intern_atom('WM_NAME')
  assert.equal(aligned.length, 16)
  assert.equal(u16_at(aligned, 4), 7)
})

await test('create_window and create_gc carry their masks and geometry', () => {
  const window = create_window({ window: 0x42, parent: 0x7b, x: 3, y: 4, width: 100, height: 24, background: 0x112233 })
  assert.equal(window[0], 1)
  assert.equal(u32_at(window, 4), 0x42)
  assert.equal(u32_at(window, 8), 0x7b)
  assert.equal(u16_at(window, 12), 3)
  assert.equal(u16_at(window, 14), 4)
  assert.equal(u16_at(window, 16), 100)
  assert.equal(u16_at(window, 18), 24)
  assert.equal(u32_at(window, 28), 0x0002)
  assert.equal(u32_at(window, 32), 0x112233)

  const gc = create_gc(0x43, 0x7b)
  assert.equal(gc[0], 55)
  assert.equal(u32_at(gc, 4), 0x43)
  assert.equal(u32_at(gc, 8), 0x7b)
})

await test('configure_window packs only the requested values', () => {
  const configure = configure_window(0x42, { x: 5, y: 6, width: 100, height: 24, border_width: 0 })
  assert.equal(configure[0], 12)
  assert.equal(u32_at(configure, 4), 0x42)
  assert.equal(u16_at(configure, 8), 31)
  assert.equal(u32_at(configure, 12), 5)
  assert.equal(u32_at(configure, 16), 6)
  assert.equal(u32_at(configure, 20), 100)
  assert.equal(u32_at(configure, 24), 24)
  assert.equal(u32_at(configure, 28), 0)
  assert.equal(configure.length, 32)

  const narrow = configure_window(0x42, { width: 32 })
  assert.equal(u16_at(narrow, 8), 4)
  assert.equal(narrow.length, 16)
})

await test('ChangeProperty encodes string and u32 formats', () => {
  const property = change_property_u32(0x42, 0x10, 0x11, [0, 5, 9])
  assert.equal(property[0], 18)
  assert.equal(u32_at(property, 4), 0x42)
  assert.equal(u32_at(property, 8), 0x10)
  assert.equal(u32_at(property, 12), 0x11)
  assert.equal(property[16], 32)
  assert.equal(u32_at(property, 20), 3)
  assert.equal(u32_at(property, 24), 0)
  assert.equal(u32_at(property, 32), 9)

  const string = change_property_string(0x42, 0x10, 0x11, 'bar')
  assert.equal(string[16], 8)
  assert.equal(u32_at(string, 20), 3)
  assert.equal(text(string.subarray(24, 27)), 'bar')
  assert.equal(string.length, 28)
})

await test('map_window and select_input encode their masks', () => {
  const mapped = map_window(0x42)
  assert.equal(mapped[0], 8)
  assert.equal(u32_at(mapped, 4), 0x42)

  const selected = select_input(0x42, EVENT_MASK.BUTTON_PRESS | EVENT_MASK.EXPOSURE)
  assert.equal(selected[0], 2)
  assert.equal(u32_at(selected, 4), 0x42)
  assert.equal(u32_at(selected, 8), 0x0800)
  assert.equal(u32_at(selected, 12), (1 << 2) | (1 << 15))
  assert.equal(selected.length, 16)
})

await test('put_image splits a ZPixmap header from its pixels', () => {
  const image = put_image({ drawable: 0x42, gc: 0x43, width: 4, height: 2, dst_y: 7, depth: 24, bytes: new Uint8Array(32) })
  assert.equal(image[0], 72)
  assert.equal(image[1], 2)
  assert.equal(u16_at(image, 2), image.length / 4)
  assert.equal(u32_at(image, 4), 0x42)
  assert.equal(u32_at(image, 8), 0x43)
  assert.equal(u16_at(image, 12), 4)
  assert.equal(u16_at(image, 14), 2)
  assert.equal(image[21], 24)
  assert.equal(image.length, 24 + 32)
})

await test('ClientMessage and SendEvent round-trip through parse_event', () => {
  const message = client_message({ window: 0x7b, type: 0x123, data: [1, 2, 3, 4, 5] })
  assert.equal(message.length, 32)
  assert.equal(message[0], 33)
  assert.equal(message[1], 32)
  assert.equal(u32_at(message, 4), 0x7b)
  assert.equal(u32_at(message, 8), 0x123)
  assert.equal(u32_at(message, 12), 1)
  assert.equal(u32_at(message, 28), 5)

  const parsed = parse_event(message)
  assert.equal(parsed.type, 33)
  assert.equal(parsed.window, 0x7b)
  assert.equal(parsed.message_type, 0x123)
  assert.deepEqual(parsed.data, [1, 2, 3, 4, 5])

  const sent = send_event({ destination: 0x7b, event_mask: EVENT_MASK.STRUCTURE_NOTIFY, event: message })
  assert.equal(sent[0], 25)
  assert.equal(sent.length, 44)
  assert.equal(u32_at(sent, 4), 0x7b)
  assert.equal(u32_at(sent, 8), EVENT_MASK.STRUCTURE_NOTIFY)
  assert.equal(sent[12], 33)

  const short = client_message({ window: 1, type: 2, format: 16, data: [7, 8] })
  assert.equal(short[1], 16)
  assert.deepEqual(parse_event(short).data.slice(0, 2), [7, 8])
})

await test('core events and replies parse into named fields', () => {
  const press = event_of(4, [[24, 17], [26, 9]])
  new DataView(press.buffer).setUint32(12, 0x200001, true)
  const parsed = parse_event(press)
  assert.equal(parsed.type, 4)
  assert.equal(parsed.window, 0x200001)
  assert.equal(parsed.x, 17)
  assert.equal(parsed.y, 9)

  assert.equal(parse_event(event_of(12, [])).type, 12)
  assert.equal(parse_event(event_of(17, [])).type, 17)
  assert.equal(parse_event(event_of(18, [])).from_configure ?? 0, 0)
  assert.equal(parse_event(event_of(0, [])).type, 0)
  assert.equal(parse_event(event_of(1, [])).type, 1)
  assert.equal(packet_bytes(event_of(1, [])), 32)
})

await test('selection and property replies parse by offset', () => {
  const owner_reply = new Uint8Array(32)
  owner_reply[0] = 1
  new DataView(owner_reply.buffer).setUint32(8, 0x4242, true)
  assert.equal(selection_owner(owner_reply), 0x4242)

  const reply = new Uint8Array(40)
  reply[0] = 1
  reply[1] = 32
  const view = new DataView(reply.buffer)
  view.setUint32(8, 0x10, true)
  view.setUint32(16, 2, true)
  view.setUint32(32, 7, true)
  view.setUint32(36, 9, true)
  const property = parse_property(reply)
  assert.equal(property.format, 32)
  assert.equal(property.type, 0x10)
  assert.equal(property.count, 2)
  assert.deepEqual(property.values, [7, 9])
})

await test('concat and request_length keep packets word aligned', () => {
  assert.equal(concat([new Uint8Array([1]), new Uint8Array([2, 3])]).length, 3)
  assert.equal(request_length(0), 4)
  assert.equal(request_length(65535), 262140)
})
