// rt:net head parsing — the request head slice and the packed header blob.

import { Headers } from './headers.js'

const headDecoder = new globalThis.TextDecoder()

/** Decode `raw[start:end]` (a UTF-8 slice) to a string. */
function headStr(raw, start, end) {
  return headDecoder.decode(raw.subarray(start, end))
}

/**
 * Parse a raw request head — `METHOD SP TARGET SP VERSION CRLF headers CRLF` —
 * straight out of the tick's blob. Only called when a handler reads the
 * request's method/url/headers; the hello-world path never does.
 */
export function parseHead(view, off, len) {
  const end = off + len
  let i = off
  let s = i
  while (i < end && view[i] !== 0x20) i++
  const method = headStr(view, s, i)
  i++
  s = i
  while (i < end && view[i] !== 0x20 && view[i] !== 0x0d) i++
  const url = headStr(view, s, i)
  while (i < end && view[i] !== 0x0a) i++
  i++
  const headers = new Headers()
  while (i < end && view[i] !== 0x0d && view[i] !== 0x0a) {
    const ns = i
    while (i < end && view[i] !== 0x3a) i++
    const ne = i
    i++
    if (i < end && view[i] === 0x20) i++
    const vs = i
    while (i < end && view[i] !== 0x0d && view[i] !== 0x0a) i++
    headers.appendTrusted(headStr(view, ns, ne), headStr(view, vs, i))
    while (i < end && view[i] !== 0x0a) i++
    i++
  }
  return { method, url, headers }
}

/**
 * Build a `Headers` from the native packed blob `name\0value\0name\0value\0…`.
 * Only runs if/when a handler actually reads `request.headers`.
 */
export function headersFromBlob(blob) {
  const headers = new Headers()
  if (typeof blob === 'string' && blob.length > 0) {
    let i = 0
    while (i < blob.length) {
      const nameEnd = blob.indexOf('\0', i)
      if (nameEnd < 0) break
      const valueEnd = blob.indexOf('\0', nameEnd + 1)
      if (valueEnd < 0) break
      headers.appendTrusted(blob.slice(i, nameEnd), blob.slice(nameEnd + 1, valueEnd))
      i = valueEnd + 1
    }
  }
  return headers
}
