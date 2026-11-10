// Codec conformance: byte order, padding, setup packets, request fixtures,
// reply sizing, the extension registry and the core request schema.

import { test, assert } from 'test:runner'
import { reader } from 'rt:x11/server/protocol/reader.js'
import { writer, reply_header, finish_reply, event_header, finish_event } from 'rt:x11/server/protocol/writer.js'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { SCHEMA, FIELD_TYPES } from 'rt:x11/server/protocol/schema.js'
import { EXTENSIONS, EXTENSION_BY_NAME } from 'rt:x11/server/protocol/extensions.js'
import { hex_to_bytes, bytes_to_hex } from './fixtures/bytes.js'
import {
  SETUP_REQUEST,
  SETUP_REQUEST_BIG,
  SETUP_REQUEST_HEX,
  SETUP_REQUEST_BIG_HEX,
  SETUP_SUCCESS_PREFIX,
  SETUP_SUCCESS_PREFIX_HEX,
  ID_BASE,
  ID_MASK,
} from './fixtures/setup-request-little.js'
import { REQUESTS, REQUEST_HEX } from './fixtures/requests.js'
import { EXTENSION_QUERY, MAJOR_PLACEHOLDER } from './fixtures/extensions.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const parse_setup_request = (bytes) => {
  const r = reader(bytes, bytes[0] !== 0x42)
  return {
    order: r.u8(),
    unused: r.u8(),
    major: r.u16(),
    minor: r.u16(),
    nameLength: r.u16(),
    dataLength: r.u16(),
    pad: r.u16(),
  }
}

const valid_field_type = (type) => {
  if (FIELD_TYPES.includes(type)) return true
  if (/^PAD\(\d+\)$/.test(type)) return true
  if (/^STRING8\(\d+\)$/.test(type)) return true
  if (!/^LIST\(.+\)$/.test(type)) return false
  return valid_field_type(type.slice(5, -1))
}

await test('little-endian values round-trip byte for byte', () => {
  const w = writer({ little: true })
  w.u8(0x12).u16(0x3456).u32(0x789abcde).i16(-2).i32(-3)
  const bytes = w.finish()
  const r = reader(bytes, true)
  assert.equal(r.u8(), 0x12)
  assert.equal(r.u16(), 0x3456)
  assert.equal(r.u32(), 0x789abcde)
  assert.equal(r.i16(), -2)
  assert.equal(r.i32(), -3)
  assert.equal(r.remaining, 0)
  assert.equal(bytes_to_hex(bytes.subarray(0, 4)), '12 56 34 de')
})

await test('big-endian values round-trip byte for byte', () => {
  const w = writer({ little: false })
  w.u16(0x3456).u32(0x789abcde)
  const bytes = w.finish()
  assert.equal(bytes_to_hex(bytes), '34 56 78 9a bc de')
  const r = reader(bytes, false)
  assert.equal(r.u16(), 0x3456)
  assert.equal(r.u32(), 0x789abcde)
})

await test('align pads to a four-byte boundary with zeroes', () => {
  const w = writer({ little: true })
  w.u8(0x01).align()
  assert.equal(w.length, 4)
  assert.deepEqual([...w.finish()], [0x01, 0, 0, 0])

  const r = reader(Uint8Array.from([0x01, 0, 0, 0]), true)
  assert.equal(r.u8(), 0x01)
  r.align()
  assert.equal(r.position, 4)
})

await test('reader rejects reads past the packet end', () => {
  const r = reader(Uint8Array.from([0x01, 0x02]), true)
  assert.throws(() => r.u32(), RangeError)
  assert.throws(() => r.take(3), RangeError)
})

await test('setup requests parse in both byte orders', () => {
  assert.equal(bytes_to_hex(SETUP_REQUEST), SETUP_REQUEST_HEX)
  assert.equal(bytes_to_hex(SETUP_REQUEST_BIG), SETUP_REQUEST_BIG_HEX)

  const little = parse_setup_request(SETUP_REQUEST)
  assert.equal(little.order, 0x6c)
  assert.equal(little.unused, 0)
  assert.equal(little.major, 11)
  assert.equal(little.minor, 0)
  assert.equal(little.nameLength, 0)
  assert.equal(little.dataLength, 0)
  assert.equal(little.pad, 0)

  const big = parse_setup_request(SETUP_REQUEST_BIG)
  assert.equal(big.order, 0x42)
  assert.equal(big.major, 11)
  assert.equal(big.nameLength, 0)
  assert.equal(big.dataLength, 0)
})

await test('setup success prefix carries the negotiated id space', () => {
  const bytes = SETUP_SUCCESS_PREFIX
  const view = view_of(bytes)
  assert.equal(bytes.length, 40)
  assert.equal(bytes_to_hex(bytes), SETUP_SUCCESS_PREFIX_HEX)
  assert.equal(view.getUint8(0), 1)
  assert.equal(view.getUint16(2, true), 11)
  assert.equal(view.getUint16(4, true), 0)
  assert.equal(view.getUint32(12, true), ID_BASE)
  assert.equal(view.getUint32(16, true), ID_MASK)
  assert.equal(view.getUint16(24, true), 7)
  assert.equal(view.getUint16(34, true), 65535)
  assert.equal(view.getUint8(36), 1)
  assert.equal(view.getUint8(37), 1)
})

await test('request fixtures decode to the schema opcodes', () => {
  const schema = new Map(SCHEMA.map((entry) => [entry.name, entry]))

  for (const request of REQUESTS) {
    const bytes = hex_to_bytes(request.hex)
    const view = view_of(bytes)
    assert.equal(bytes[0], request.opcode, `${request.name} opcode`)
    assert.equal(bytes[0], CORE[request.name], `${request.name} core opcode`)
    assert.equal(view.getUint16(2, true), bytes.length / 4, `${request.name} length field`)
    assert.ok(schema.has(request.name), `${request.name} is in the schema`)
    assert.equal(schema.get(request.name).opcode, request.opcode)
    assert.equal(REQUEST_HEX[request.name], request.hex)
  }
})

await test('request fixture payloads are byte exact', () => {
  const intern = reader(hex_to_bytes(REQUEST_HEX.InternAtom), true)
  assert.equal(intern.u8(), 16)
  assert.equal(intern.u8(), 0)
  assert.equal(intern.u16(), 4)
  assert.equal(intern.u16(), 7)
  assert.equal(intern.u16(), 0)
  assert.equal(intern.string8(7), 'WM_NAME')
  assert.equal(intern.remaining, 1)
  intern.align()
  assert.equal(intern.remaining, 0)

  const query = reader(hex_to_bytes(REQUEST_HEX.QueryExtension), true)
  query.skip(4)
  const length = query.u16()
  query.skip(2)
  assert.equal(query.string8(length), 'BIG-REQUESTS')
  assert.equal(query.remaining, 0)

  const property = reader(hex_to_bytes(REQUEST_HEX.GetProperty), true)
  assert.equal(property.u8(), 20)
  assert.equal(property.u8(), 0)
  assert.equal(property.u16(), 6)
  assert.equal(property.u32(), 0x100)
  assert.equal(property.u32(), 39)
  assert.equal(property.u32(), 0)
  assert.equal(property.u32(), 0)
  assert.equal(property.u32(), 256)
  assert.equal(property.remaining, 0)

  const map = reader(hex_to_bytes(REQUEST_HEX.MapWindow), true)
  assert.equal(map.u8(), 8)
  map.skip(3)
  assert.equal(map.u32(), 0x100)

  const geometry = reader(hex_to_bytes(REQUEST_HEX.GetGeometry), true)
  assert.equal(geometry.u8(), 14)
  geometry.skip(3)
  assert.equal(geometry.u32(), 0x100)
})

await test('replies and events are exact 32-byte multiples', () => {
  const w = writer({ little: true })
  const length_at = reply_header(w, 0, 7)
  w.u32(0xdeadbeef)
  const reply = finish_reply(w, length_at)
  const reply_view = view_of(reply)
  assert.equal(reply.length, 32)
  assert.equal(reply_view.getUint8(0), 1)
  assert.equal(reply_view.getUint16(2, true), 7)
  assert.equal(reply_view.getUint32(4, true), 0)
  assert.equal(reply_view.getUint32(8, true), 0xdeadbeef)

  const e = event_header(writer({ little: true }), 12, 0, 3)
  const event = finish_event(e)
  assert.equal(event.length, 32)
  assert.equal(event[0], 12)
})

await test('the extension registry is unique and internally consistent', () => {
  const names = EXTENSIONS.map((extension) => extension.name)
  assert.equal(new Set(names).size, names.length)
  assert.equal(names.length, 18)

  for (const extension of EXTENSIONS) {
    assert.equal(EXTENSION_BY_NAME[extension.name], extension)
    assert.equal(extension.version.length, 2)
    assert.ok(extension.version[0] >= 0 && extension.version[1] >= 0)
    assert.ok(extension.events >= 0 && extension.errors >= 0)
    if (extension.firstEvent !== 0) {
      assert.ok(extension.firstEvent >= 64 && extension.firstEvent < 256)
      assert.ok(extension.firstEvent + extension.events <= 256)
    }
    if (extension.firstError !== 0) {
      assert.ok(extension.firstError >= 64 && extension.firstError < 256)
      assert.ok(extension.firstError + extension.errors <= 256)
    }
  }
})

await test('extension query fixtures match the registry and wire layout', () => {
  assert.equal(EXTENSION_QUERY.length, EXTENSIONS.length)

  for (const fixture of EXTENSION_QUERY) {
    const extension = EXTENSION_BY_NAME[fixture.name]
    assert.ok(extension, `${fixture.name} is registered`)

    const query = hex_to_bytes(fixture.query)
    const query_view = view_of(query)
    assert.equal(query[0], CORE.QueryExtension)
    assert.equal(query_view.getUint16(2, true), query.length / 4)
    assert.equal(query_view.getUint16(4, true), fixture.name.length)
    assert.equal(new TextDecoder().decode(query.subarray(8, 8 + fixture.name.length)), fixture.name)

    const version = hex_to_bytes(fixture.version)
    const version_view = view_of(version)
    assert.equal(version[0], MAJOR_PLACEHOLDER)
    assert.equal(version[1], fixture.minor)
    assert.equal(version_view.getUint16(2, true), version.length / 4)
  }
})

await test('schema opcodes are unique and reference core requests', () => {
  const opcodes = SCHEMA.map((entry) => entry.opcode)
  assert.equal(new Set(opcodes).size, opcodes.length)
  assert.equal(SCHEMA.length, 51)

  for (const entry of SCHEMA) {
    assert.equal(entry.opcode, CORE[entry.name], `${entry.name} opcode`)
    assert.ok(Array.isArray(entry.fields))
    for (const [field, type] of entry.fields) {
      assert.ok(typeof field === 'string' && field.length > 0)
      assert.ok(valid_field_type(type), `${entry.name}.${field} type ${type}`)
    }
  }
})
