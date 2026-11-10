import { Headers } from '../net/headers.js'

const decoder = new TextDecoder()
const CRLF = [13, 10, 13, 10]
const LF = [10, 10]

const client_addr = (headers) => (headers.get('x-forwarded-for') ?? '').split(',')[0].trim()

export function cgiEnv(request, url) {
  const headers = request.headers
  const env = {
    GATEWAY_INTERFACE: 'CGI/1.1',
    SERVER_PROTOCOL: 'HTTP/1.1',
    REQUEST_METHOD: request.method,
    REQUEST_URI: `${url.pathname}${url.search}`,
    QUERY_STRING: url.search.slice(1),
    PATH_INFO: url.pathname,
    SCRIPT_NAME: '',
    SERVER_NAME: url.hostname,
    SERVER_PORT: url.port || (url.protocol === 'https:' ? '443' : '80'),
    HTTPS: url.protocol === 'https:' ? 'on' : 'off',
    REMOTE_ADDR: client_addr(headers),
    CONTENT_TYPE: headers.get('content-type') ?? '',
    CONTENT_LENGTH: headers.get('content-length') ?? '',
  }
  for (const [name, value] of headers) {
    const key = name.toLowerCase()
    if (key === 'content-type' || key === 'content-length') continue
    env[`HTTP_${key.toUpperCase().replace(/-/g, '_')}`] = value
  }
  return env
}

export function head_end(buffer) {
  for (const [delimiter, length] of [
    [CRLF, CRLF.length],
    [LF, LF.length],
  ]) {
    const index = find(buffer, delimiter)
    if (index !== -1) return { index, length }
  }
  return null
}

export function parse_head(bytes) {
  const headers = new Headers()
  let status = null
  for (const line of decoder.decode(bytes).split(/\r?\n/)) {
    if (line.length === 0) continue
    const colon = line.indexOf(':')
    if (colon === -1) continue
    const name = line.slice(0, colon).trim().toLowerCase()
    const value = line.slice(colon + 1).trim()
    if (name === 'status') {
      status = Number(value.slice(0, 3)) || 200
      continue
    }
    headers.append(name, value)
  }
  if (status === null) status = headers.has('location') ? 302 : 200
  return { headers, status }
}

export function split_head(buffer) {
  const end = head_end(buffer)
  if (end === null) return null
  const head = parse_head(buffer.subarray(0, end.index))
  return { ...head, body: buffer.subarray(end.index + end.length) }
}

function find(buffer, needle) {
  outer: for (let index = 0; index <= buffer.length - needle.length; index += 1) {
    for (let offset = 0; offset < needle.length; offset += 1) {
      if (buffer[index + offset] !== needle[offset]) continue outer
    }
    return index
  }
  return -1
}
