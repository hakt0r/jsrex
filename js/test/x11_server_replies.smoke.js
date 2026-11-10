// Reply framing: the data byte, the length field and the 32-byte slot.

import { test, assert } from 'test:runner'
import { reply } from 'rt:x11/server/protocol/replies.js'

const view = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
const at8 = (bytes, offset) => view(bytes).getUint8(offset)
const at16 = (bytes, offset) => view(bytes).getUint16(offset, true)
const at32 = (bytes, offset) => view(bytes).getUint32(offset, true)
const extra_words = (bytes) => at32(bytes, 4)

await test('a short reply pads to one 32-byte slot', () => {
  const bytes = reply(7, 3, (w) => w.u32(0x11223344))
  assert.equal(bytes.length, 32)
  assert.equal(at8(bytes, 0), 1)
  assert.equal(at8(bytes, 1), 3)
  assert.equal(at16(bytes, 2), 7)
  assert.equal(extra_words(bytes), 0)
  assert.equal(at32(bytes, 8), 0x11223344)
})

await test('get-window-attributes keeps backing-store in the data byte', () => {
  const bytes = reply(2, 1, (w) => {
    w.u32(0x21).u16(1).u8(0).u8(0)
    w.u32(0xffffffff).u32(0)
    w.u8(0).u8(1).u8(2).u8(0)
    w.u32(0).u32(0x20).u32(0x20)
    w.u16(0).pad(2)
  })
  assert.equal(bytes.length, 44)
  assert.equal(at8(bytes, 1), 1)
  assert.equal(extra_words(bytes), 3)
  assert.equal(at32(bytes, 8), 0x21)
  assert.equal(at16(bytes, 12), 1)
  assert.equal(at8(bytes, 26), 2)
  assert.equal(at32(bytes, 36), 0x20)
  assert.equal(at16(bytes, 40), 0)
})

await test('get-geometry puts depth in the data byte', () => {
  const bytes = reply(3, 24, (w) => {
    w.u32(0x100).i16(1).i16(2).u16(640).u16(480).u16(0).pad(2)
  })
  assert.equal(bytes.length, 32)
  assert.equal(at8(bytes, 1), 24)
  assert.equal(extra_words(bytes), 0)
  assert.equal(at32(bytes, 8), 0x100)
  assert.equal(at16(bytes, 12), 1)
  assert.equal(at16(bytes, 14), 2)
  assert.equal(at16(bytes, 16), 640)
  assert.equal(at16(bytes, 20), 0)
})

await test('list-extensions keeps the count in the data byte', () => {
  const names = ['XFIXES', 'DRI3']
  const bytes = reply(7, names.length, (w) => {
    w.pad(24)
    for (const name of names) w.u8(name.length).string8(name)
  })
  assert.equal(at8(bytes, 1), 2)
  assert.equal(at8(bytes, 8), 0)
  const text = (start, end) => new TextDecoder().decode(bytes.subarray(start, end))
  assert.equal(at8(bytes, 32), 6)
  assert.equal(text(33, 39), 'XFIXES')
  assert.equal(at8(bytes, 39), 4)
  assert.equal(text(40, 44), 'DRI3')
  assert.equal(extra_words(bytes), 3)
  assert.equal(bytes.length, 44)
})

await test('get-keyboard-mapping places keysyms after the fixed slot', () => {
  const keysyms = [0x61, 0x41, 0x62, 0x42]
  const bytes = reply(9, 2, (w) => {
    w.pad(24)
    for (const keysym of keysyms) w.u32(keysym)
  })
  assert.equal(at8(bytes, 1), 2)
  assert.equal(at32(bytes, 32), 0x61)
  assert.equal(at32(bytes, 36), 0x41)
  assert.equal(at32(bytes, 40), 0x62)
  assert.equal(at32(bytes, 44), 0x42)
  assert.equal(bytes.length, 48)
  assert.equal(extra_words(bytes), 4)
})

await test('get-modifier-mapping places keycodes after the fixed slot', () => {
  const keycodes = Uint8Array.from([50, 62, 0, 0, 0, 0, 0, 0])
  const bytes = reply(10, 1, (w) => w.pad(24).bytes(keycodes))
  assert.equal(at8(bytes, 1), 1)
  assert.equal(at8(bytes, 32), 50)
  assert.equal(at8(bytes, 33), 62)
  assert.equal(bytes.length, 40)
  assert.equal(extra_words(bytes), 2)
})

await test('query-colors pads every RGB record to eight bytes', () => {
  const colors = [{ red: 0x1111, green: 0x2222, blue: 0x3333 }, { red: 0x4444, green: 0x5555, blue: 0x6666 }]
  const bytes = reply(11, 0, (w) => {
    w.u16(colors.length).pad(22)
    for (const color of colors) w.u16(color.red).u16(color.green).u16(color.blue).pad(2)
  })
  assert.equal(at16(bytes, 8), 2)
  assert.equal(at16(bytes, 32), 0x1111)
  assert.equal(at16(bytes, 36), 0x3333)
  assert.equal(at16(bytes, 38), 0)
  assert.equal(at16(bytes, 40), 0x4444)
  assert.equal(at16(bytes, 46), 0)
  assert.equal(bytes.length, 48)
  assert.equal(extra_words(bytes), 4)
})

await test('query-font carries pad after each char-info record', () => {
  const char_info = (w) => w.i16(0).i16(7).i16(8).i16(11).i16(3).u16(0)
  const bytes = reply(12, 0, (w) => {
    char_info(w).pad(4)
    char_info(w).pad(4)
    w.u16(0).u16(255).u16(0).u16(0)
    w.u8(0).u8(0).u8(0).u8(1)
    w.i16(11).i16(3)
    w.u32(2)
    char_info(w)
    char_info(w)
  })
  assert.equal(at8(bytes, 0), 1)
  assert.equal(at8(bytes, 1), 0)
  assert.equal(at16(bytes, 40), 0)
  assert.equal(at16(bytes, 42), 255)
  assert.equal(at8(bytes, 48), 0)
  assert.equal(at8(bytes, 51), 1)
  assert.equal(at16(bytes, 52), 11)
  assert.equal(at32(bytes, 56), 2)
  assert.equal(at16(bytes, 60), 0)
  assert.equal(at16(bytes, 62), 7)
  assert.equal(at16(bytes, 72), 0)
  assert.equal(bytes.length, 84)
  assert.equal(extra_words(bytes), 13)
})

await test('get-property puts the format in the data byte', () => {
  const data = Uint8Array.from([1, 2, 3, 4, 5])
  const bytes = reply(13, 8, (w) => {
    w.u32(31).u32(0).u32(data.length).pad(12).bytes(data)
  })
  assert.equal(at8(bytes, 1), 8)
  assert.equal(at32(bytes, 8), 31)
  assert.equal(at32(bytes, 12), 0)
  assert.equal(at32(bytes, 16), 5)
  assert.equal(at8(bytes, 32), 1)
  assert.equal(at8(bytes, 36), 5)
  assert.equal(bytes.length, 40)
  assert.equal(extra_words(bytes), 2)
})

await test('get-image puts depth in the data byte and data after the slot', () => {
  const pixels = Uint8Array.from([9, 8, 7, 6, 5, 4, 3, 2])
  const bytes = reply(14, 24, (w) => w.u32(0x21).pad(20).bytes(pixels))
  assert.equal(at8(bytes, 1), 24)
  assert.equal(at32(bytes, 8), 0x21)
  assert.equal(at8(bytes, 32), 9)
  assert.equal(bytes.length, 40)
  assert.equal(extra_words(bytes), 2)
})

await test('xc-misc get-version uses 16-bit fields at offsets 8 and 10', () => {
  const bytes = reply(15, 0, (w) => w.u16(1).u16(1))
  assert.equal(at8(bytes, 1), 0)
  assert.equal(at16(bytes, 8), 1)
  assert.equal(at16(bytes, 10), 1)
  assert.equal(bytes.length, 32)
  assert.equal(extra_words(bytes), 0)
})

await test('alloc-color replies pad to exactly one slot', () => {
  const bytes = reply(16, 0, (w) => w.u16(0xff00).u16(0).u16(0x1000).pad(2).u32(0xff0000))
  assert.equal(at16(bytes, 8), 0xff00)
  assert.equal(at32(bytes, 16), 0xff0000)
  assert.equal(bytes.length, 32)
  assert.equal(extra_words(bytes), 0)
})
