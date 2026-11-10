// rt:net UTF-8 helpers — the only place strings meet bytes on this surface.

let encoder
let lastEncodedText = null
let lastEncodedBytes = null

export function encodeUtf8(text) {
  const s = String(text)
  // Memoize the last string→bytes: handlers commonly return the same constant
  // body every request, and re-encoding it allocates a fresh array each time.
  if (s === lastEncodedText) return lastEncodedBytes
  encoder ??= new globalThis.TextEncoder()
  const bytes = encoder.encode(s)
  lastEncodedText = s
  lastEncodedBytes = bytes
  return bytes
}

export function decodeUtf8(bytes) {
  if (bytes == null) return ''
  if (typeof bytes === 'string') return bytes
  return new globalThis.TextDecoder().decode(bytes)
}
