// A minimal DER reader/writer, shared (boot-internal, not public API) by the
// `crypto` surface's JWK ↔ PKCS#8/SPKI conversion. Only the TLV shapes those
// formats use: SEQUENCE, INTEGER, OCTET STRING, BIT STRING, OID, NULL and the
// context-tagged `[0]`/`[1]` fields of RFC 5915/5958.
function installDer(globalThis) {
  const TAG = { INTEGER: 0x02, BIT_STRING: 0x03, OCTET_STRING: 0x04, NULL: 0x05, OID: 0x06, SEQUENCE: 0x30 }

  const read = (bytes, offset = 0) => {
    const tag = bytes[offset]
    let length = bytes[offset + 1]
    let start = offset + 2
    if (length & 0x80) {
      const count = length & 0x7f
      length = 0
      for (let i = 0; i < count; i++) length = length * 256 + bytes[start + i]
      start += count
    }
    return { tag, content: bytes.subarray(start, start + length), end: start + length }
  }

  const readAll = (bytes) => {
    const elements = []
    let offset = 0
    while (offset < bytes.length) {
      const element = read(bytes, offset)
      elements.push(element)
      offset = element.end
    }
    return elements
  }

  const concat = (...parts) => {
    const total = parts.reduce((sum, part) => sum + part.length, 0)
    const out = new Uint8Array(total)
    let offset = 0
    for (const part of parts) {
      out.set(part, offset)
      offset += part.length
    }
    return out
  }

  const encode = (tag, content) => {
    const length = encodeLength(content.length)
    const out = new Uint8Array(1 + length.length + content.length)
    out[0] = tag
    out.set(length, 1)
    out.set(content, 1 + length.length)
    return out
  }

  const encodeLength = (length) => {
    if (length < 0x80) return Uint8Array.of(length)
    const digits = []
    let rest = length
    while (rest > 0) {
      digits.unshift(rest & 0xff)
      rest >>= 8
    }
    return Uint8Array.of(0x80 | digits.length, ...digits)
  }

  const sequence = (...parts) => encode(TAG.SEQUENCE, concat(...parts))
  const octetString = (bytes) => encode(TAG.OCTET_STRING, bytes)
  const bitString = (bytes) => encode(TAG.BIT_STRING, concat(Uint8Array.of(0), bytes))
  const oid = (bytes) => encode(TAG.OID, bytes)
  const NULL = Uint8Array.of(TAG.NULL, 0)

  // SEC 1 / RFC 8017 reject a leading 0x00 only when the next byte's high bit
  // is clear; canonical form needs one when it is set.
  const integer = (bytes) => {
    let start = 0
    while (start < bytes.length - 1 && bytes[start] === 0) start++
    const trimmed = bytes.subarray(start)
    const content = trimmed[0] & 0x80 ? concat(Uint8Array.of(0), trimmed) : trimmed
    return encode(TAG.INTEGER, content)
  }

  const unsigned = (bytes) => {
    let start = 0
    while (start < bytes.length - 1 && bytes[start] === 0) start++
    return bytes.subarray(start)
  }

  const leftPad = (bytes, length) => {
    if (bytes.length >= length) return unsigned(bytes)
    return concat(new Uint8Array(length - bytes.length), unsigned(bytes))
  }

  globalThis.__der = { read, readAll, concat, encode, sequence, octetString, bitString, oid, NULL, integer, unsigned, leftPad }
}
installDer(globalThis)
