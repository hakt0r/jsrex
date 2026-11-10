// rt:net content decoding — stream gzip/deflate bodies through DecompressionStream.

const FORMATS = { gzip: 'gzip', deflate: 'deflate' }
const IDENTITY = 'identity'

export function decodeBody(body, headers) {
  const encoding = (headers.get('content-encoding') ?? IDENTITY).trim().toLowerCase()
  const format = FORMATS[encoding]
  if (format === undefined) return body
  return body.pipeThrough(new globalThis.DecompressionStream(format))
}
