// rt:net compact buffer — the reusable response buffer for the submit seam.

const headEncoder = new globalThis.TextEncoder()

const MIN_RESP_BUF = 1 << 16
const MAX_RETAINED_BUF = 1 << 22
const SHRINK_RATIO = 4

let respBuf = new Uint8Array(MIN_RESP_BUF)

export function ensureRespBuf(cap) {
  if (respBuf.length < cap) respBuf = sizedFor(cap)
  else if (respBuf.length > MAX_RETAINED_BUF && respBuf.length > cap * SHRINK_RATIO) respBuf = sizedFor(cap)
  return respBuf
}

const sizedFor = (cap) => {
  let size = MIN_RESP_BUF
  while (size < cap) size *= 2
  return new Uint8Array(size)
}

/** Write `str` as UTF-8 at `off`; returns the new offset. ASCII never allocates. */
export function writeStrInto(buf, off, str) {
  const n = str.length
  let ascii = true
  for (let i = 0; i < n; i++) {
    if (str.charCodeAt(i) >= 0x80) {
      ascii = false
      break
    }
  }
  if (ascii) {
    for (let i = 0; i < n; i++) buf[off++] = str.charCodeAt(i)
    return off
  }
  return off + headEncoder.encodeInto(str, buf.subarray(off)).written
}

/** Write `Name: value\r\n` for every header; returns the new offset. */
export function writeHeadersInto(buf, off, headers) {
  for (const [name, value] of headers) {
    off = writeStrInto(buf, off, name)
    buf[off++] = 0x3a
    buf[off++] = 0x20
    off = writeStrInto(buf, off, value)
    buf[off++] = 0x0d
    buf[off++] = 0x0a
  }
  return off
}
