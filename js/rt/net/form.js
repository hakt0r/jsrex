// rt:net form parsing — turn a request/response body into a `FormData`.
//
// Handles `application/x-www-form-urlencoded` and `multipart/form-data`. The
// multipart scan works on bytes so file parts stay binary-clean.

import { decodeUtf8 } from './utf8.js'

const encoder = new TextEncoder()
const decoder = new TextDecoder()
const BLANK_LINE = Uint8Array.of(13, 10, 13, 10)
const URLENCODED = 'application/x-www-form-urlencoded'

export function parseFormData(bytes, contentType = '') {
  const body = bytes ?? new Uint8Array(0)
  const type = String(contentType).toLowerCase()
  if (type.startsWith(URLENCODED)) return urlEncoded(decodeUtf8(body))
  const boundary = multipartBoundary(type)
  return boundary ? multipart(body, boundary) : new globalThis.FormData()
}

const urlEncoded = (text) => {
  const form = new globalThis.FormData()
  for (const pair of text.split('&')) {
    if (pair === '') continue
    const index = pair.indexOf('=')
    const name = index < 0 ? pair : pair.slice(0, index)
    const value = index < 0 ? '' : pair.slice(index + 1)
    form.append(decodeComponent(name), decodeComponent(value))
  }
  return form
}

const decodeComponent = (text) => decodeURIComponent(text.replace(/\+/g, ' '))

const multipartBoundary = (type) => {
  const match = /boundary=("?)([^";]+)\1/.exec(type)
  return match ? match[2] : null
}

const multipart = (body, boundary) => {
  const form = new globalThis.FormData()
  const delimiter = encoder.encode(`--${boundary}`)
  for (const raw of split(body, delimiter)) {
    const part = trimCrlf(raw)
    if (part.length === 0) continue
    const head = indexOf(part, BLANK_LINE)
    if (head < 0) continue
    const fields = parsePartHead(decoder.decode(part.subarray(0, head)))
    if (fields.name == null) continue
    const content = trimCrlf(part.subarray(head + BLANK_LINE.length))
    form.append(fields.name, fields.filename != null ? new globalThis.File([content], fields.filename, { type: fields.type }) : decodeUtf8(content))
  }
  return form
}

const parsePartHead = (text) => {
  const out = { name: null, filename: null, type: '' }
  for (const line of text.split('\r\n')) {
    const colon = line.indexOf(':')
    if (colon < 0) continue
    const key = line.slice(0, colon).trim().toLowerCase()
    const value = line.slice(colon + 1).trim()
    if (key === 'content-disposition') readDisposition(out, value)
    else if (key === 'content-type') out.type = value
  }
  return out
}

const readDisposition = (out, value) => {
  const name = /name="([^"]*)"/.exec(value)
  const filename = /filename="([^"]*)"/.exec(value)
  if (name) out.name = name[1]
  if (filename) out.filename = filename[1]
}

const split = (body, delimiter) => {
  const parts = []
  let start = 0
  for (;;) {
    const index = indexOf(body, delimiter, start)
    if (index < 0) break
    parts.push(body.subarray(start, index))
    start = index + delimiter.length
  }
  parts.push(body.subarray(start))
  return parts
}

const indexOf = (haystack, needle, from = 0) => {
  const last = haystack.length - needle.length
  outer: for (let i = from; i <= last; i++) {
    for (let j = 0; j < needle.length; j++) {
      if (haystack[i + j] !== needle[j]) continue outer
    }
    return i
  }
  return -1
}

const trimCrlf = (bytes) => {
  let start = 0
  let end = bytes.length
  while (start < end && (bytes[start] === 13 || bytes[start] === 10)) start++
  while (end > start && (bytes[end - 1] === 13 || bytes[end - 1] === 10)) end--
  return bytes.subarray(start, end)
}
