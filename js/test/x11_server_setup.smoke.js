// Setup packet conformance: the success layout, the failure shape and both
// byte orders accepted by the parser.

import { test, assert } from 'test:runner'
import { parse_setup, setup_failure, setup_success } from 'rt:x11/server/protocol/setup.js'
import { reader } from 'rt:x11/server/protocol/reader.js'

const visual = (id) => ({
  id,
  class: 4,
  bitsPerPixel: 24,
  colormapEntries: 256,
  redMask: 0x00ff0000,
  greenMask: 0x0000ff00,
  blueMask: 0x000000ff,
})

const screen = () => ({
  root: 0x100,
  defaultColormap: 0x20,
  whitePixel: 0xffffff,
  blackPixel: 0x000000,
  currentInputMasks: 0,
  width: 800,
  height: 600,
  mmWidth: 211,
  mmHeight: 158,
  minInstalledMaps: 1,
  maxInstalledMaps: 1,
  rootVisual: 0x21,
  backingStores: 0,
  saveUnders: 0,
  rootDepth: 24,
  depths: [{ depth: 24, visuals: [visual(0x21)] }],
})

await test('setup success carries the negotiated id space and one screen', () => {
  const bytes = setup_success({
    little: true,
    idBase: 0x200000,
    idMask: 0x1fffff,
    pixmapFormats: [{ depth: 24, bitsPerPixel: 32, scanlinePad: 32 }],
    screens: [screen()],
  })
  const r = reader(bytes, true)

  assert.equal(r.u8(), 1, 'success byte')
  assert.equal(r.u8(), 0, 'unused byte')
  assert.equal(r.u16(), 11, 'protocol major')
  assert.equal(r.u16(), 0, 'protocol minor')
  assert.equal(r.u16(), bytes.length / 4 - 2, 'length field')
  assert.equal(bytes.length % 4, 0, 'packet length is word aligned')

  r.u32()
  assert.equal(r.u32(), 0x200000, 'idBase')
  assert.equal(r.u32(), 0x1fffff, 'idMask')
  r.u32()

  const vendorLength = r.u16()
  assert.equal(vendorLength, 7, 'vendor length')

  assert.equal(r.u16(), 65535, 'max request length')
  assert.equal(r.u8(), 1, 'number of screens')
  assert.equal(r.u8(), 1, 'number of pixmap formats')

  r.u8()
  r.u8()
  assert.equal(r.u8(), 32, 'bitmap format scanline unit')
  assert.equal(r.u8(), 32, 'bitmap format scanline pad')
  assert.equal(r.u8(), 8, 'min keycode')
  assert.equal(r.u8(), 255, 'max keycode')
  r.pad(4)

  assert.equal(r.string8(vendorLength), 'dominux', 'vendor')
  r.skip((4 - (vendorLength & 3)) & 3)

  assert.equal(r.u8(), 24, 'format depth')
  assert.equal(r.u8(), 32, 'format bits per pixel')
  assert.equal(r.u8(), 32, 'format scanline pad')
  r.pad(5)

  assert.equal(r.u32(), 0x100, 'root id')
  r.u32()
  r.u32()
  r.u32()
  r.u32()
  assert.equal(r.u16(), 800, 'screen width')
  assert.equal(r.u16(), 600, 'screen height')
  r.u16()
  r.u16()
  r.u16()
  r.u16()
  assert.equal(r.u32(), 0x21, 'root visual')
  r.u8()
  r.u8()
  assert.equal(r.u8(), 24, 'root depth')
  assert.equal(r.u8(), 1, 'depth count')

  assert.equal(r.u8(), 24, 'depth')
  r.pad(1)
  assert.equal(r.u16(), 1, 'visuals in depth')
  r.pad(4)

  assert.equal(r.u32(), 0x21, 'visual id')
  assert.equal(r.u8(), 4, 'visual class')
  assert.equal(r.u8(), 24, 'visual bits per pixel')
  assert.equal(r.u16(), 256, 'colormap entries')
  r.u32()
  r.u32()
  r.u32()
  r.pad(4)

  assert.equal(r.remaining, 0, 'no trailing bytes')
})

await test('setup failure reports its reason length', () => {
  const reason = 'Authorization required'
  const bytes = setup_failure(reason)

  assert.equal(bytes[0], 0, 'failure byte')
  assert.equal(bytes[1], reason.length, 'reason length byte')
  assert.equal(new TextDecoder().decode(bytes.subarray(8, 8 + reason.length)), reason, 'reason text')
  assert.equal(bytes.length % 4, 0, 'packet length is word aligned')
})

await test('parse_setup accepts a big-endian request', () => {
  const bytes = Uint8Array.from([0x42, 0, 0x00, 0x0b, 0, 0, 0, 0, 0, 0, 0, 0])
  const setup = parse_setup(bytes)

  assert.ok(setup !== null, 'the request parses')
  assert.equal(setup.little, false, 'big-endian connection')
  assert.equal(setup.order, 'B', 'order byte')
  assert.equal(setup.major, 11, 'protocol major')
  assert.equal(setup.authName, '', 'no auth name on the wire')
})
