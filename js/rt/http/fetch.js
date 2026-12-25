// rt:http fetch — TLS/h2c transport for the shared fetch pipeline.

import { OPS, native } from './bridge.js'
import { Request } from '../net/request.js'
import { fetch as netFetch, performFetch } from '../net/fetch.js'

const HTTP_UPLOAD = {
  register: (id) => native(OPS.fetchUploadRegister, id),
  push: (id, chunk, end) => native(OPS.fetchUpload, { id, chunk, end }),
  cancel: (id) => native(OPS.fetchUploadCancel, id),
}

const HTTP_TRANSPORT = {
  supportsUpload: true,
  start: (request, init, uploadId) => native(OPS.fetch, httpArgs(request, init, uploadId)),
  pull: (streamId) => native(OPS.fetch, { streamId }),
  cancel: (streamId) => native(OPS.fetch, { streamId, cancel: true }),
  upload: HTTP_UPLOAD,
}

/**
 * Perform an HTTP request. `https://` URLs are driven through the TLS client on
 * the ring (`op_http_fetch`); an `http://` URL with `init.h2c: true` uses
 * prior-knowledge h2c (cleartext HTTP/2); other plaintext requests delegate to
 * `rt:net`.
 *
 * An optional `init.caCert` (a PEM string) trusts a custom CA for the request.
 * An optional `init.address` overrides the dialed `host:port`, and
 * `init.serverName` overrides the SNI / certificate-match name.
 */
export async function fetch(input, init) {
  const url = input instanceof Request ? input.url : String(input)
  if (!usesTlsTransport(url, init)) return netFetch(input, init)
  return performFetch(input, init, HTTP_TRANSPORT)
}

const usesTlsTransport = (url, init) => isHttps(url) || isCleartextH2(url, init)

const isHttps = (url) => /^https:/i.test(url)

const isCleartextH2 = (url, init) => init?.h2c === true && /^http:/i.test(url)

const httpArgs = (request, init, uploadId) => ({
  url: request.url,
  method: request.method,
  headers: request.headers.toPairs(),
  body: uploadId === null ? request.bodyBytes : undefined,
  uploadId: uploadId ?? undefined,
  caCert: init?.caCert != null ? String(init.caCert) : undefined,
  address: init?.address != null ? String(init.address) : undefined,
  serverName: init?.serverName != null ? String(init.serverName) : undefined,
  h2c: isCleartextH2(request.url, init),
  timeoutMs: timeout_ms(init),
})

const timeout_ms = (init) => {
  const value = Number(init?.timeoutMs)
  return Number.isFinite(value) && value > 0 ? value : undefined
}
