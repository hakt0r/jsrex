// xauth — parse an Xauthority file. Big-endian records, per Xau.

const text = new TextDecoder()

const record = (view, offset) => {
  const read_counted = (at) => {
    const length = view.getUint16(at, false)
    const start = at + 2
    return { bytes: new Uint8Array(view.buffer, view.byteOffset + start, length), next: start + length }
  }
  if (offset + 2 > view.byteLength) return null
  const family = view.getUint16(offset, false)
  const address = read_counted(offset + 2)
  const number = read_counted(address.next)
  const name = read_counted(number.next)
  const data = read_counted(name.next)
  return {
    family,
    address: address.bytes,
    number: text.decode(number.bytes),
    name: text.decode(name.bytes),
    data: data.bytes,
    next: data.next,
  }
}

export const parse_xauth = (bytes) => {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const entries = []
  let offset = 0
  while (offset < view.byteLength) {
    const entry = record(view, offset)
    if (entry === null || entry.next <= offset) break
    entries.push(entry)
    offset = entry.next
  }
  return entries
}

const FAMILY_LOCAL = 256
const FAMILY_WILD = 0xffff

/**
 * Find a MIT-MAGIC-COOKIE-1 entry for `display`. Address matching is relaxed:
 * a local or wildcard record wins, otherwise the display number is enough.
 */
export const find_cookie = (entries, display) => {
  const matches = entries.filter((entry) => entry.name === 'MIT-MAGIC-COOKIE-1' && entry.number === String(display))
  return matches.find((entry) => entry.family === FAMILY_LOCAL) ?? matches.find((entry) => entry.family === FAMILY_WILD) ?? matches[0] ?? null
}

export const cookie_matches = (expected, offered) => {
  if (expected === null) return true
  if (offered === null || offered.length !== expected.data.length) return false
  let diff = 0
  for (let i = 0; i < expected.data.length; i++) diff |= expected.data[i] ^ offered[i]
  return diff === 0
}
