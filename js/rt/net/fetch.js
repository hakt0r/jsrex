// rt:net fetch — the shared request/redirect/decode pipeline.

import { OPS, native } from './bridge.js'
import { Headers } from './headers.js'
import { Request } from './request.js'
import { Response } from './response.js'
import { readAllBody, streamBody } from './body.js'
import { decodeBody } from './decode.js'
import { MAX_REDIRECTS, isRedirect, nextRedirectRequest } from './redirect.js'
import { NET_UPLOAD, cancelUpload, newUploadId, pumpUpload } from './upload.js'

const DEFAULT_ACCEPT_ENCODING = 'gzip, deflate'

const NET_TRANSPORT = {
  supportsUpload: true,
  start: (request, init, uploadId) => native(OPS.fetch, fetchArgs(request, uploadId, init)),
  pull: (streamId) => native(OPS.fetch, { streamId }),
  cancel: (streamId) => native(OPS.fetch, { streamId, cancel: true }),
  upload: NET_UPLOAD,
}

export async function fetch(input, init) {
  return performFetch(input, init, NET_TRANSPORT)
}

export async function performFetch(input, init, transport) {
  const signal = init?.signal
  let request = withAcceptEncoding(toRequest(input, init))
  if (request._bodyStream() !== null && transport.supportsUpload !== true) request = await bufferedRequest(request)
  let redirected = false
  let hops = 0
  for (;;) {
    throwIfAborted(signal)
    const upload = uploadPlan(request, transport)
    if (upload !== null) transport.upload.register(upload.id)
    const uploading = upload === null ? null : pump(upload, transport)
    const started = await Promise.resolve(transport.start(request, init, upload?.id ?? null)).catch(the_error)
    const uploadError = uploading === null ? null : (await uploading) ?? null
    if (started instanceof Error) throw uploadError ?? started
    if (uploadError !== null) throw uploadError
    if (upload !== null && isRedirect(started.status)) {
      cancelStream(transport, started.streamId)
      throw new TypeError('fetch: cannot follow a redirect with a streamed request body')
    }
    if (signal?.aborted) {
      cancelStream(transport, started.streamId)
      throw abortReason(signal)
    }
    if (isRedirect(started.status) && request.redirect === 'error') {
      cancelStream(transport, started.streamId)
      throw new TypeError(`fetch: redirect rejected by mode 'error' (${started.status})`)
    }
    if (isRedirect(started.status) && request.redirect === 'follow' && hops < MAX_REDIRECTS) {
      const next = nextRedirectRequest(request, responseHead(started))
      cancelStream(transport, started.streamId)
      if (next === null) throw new TypeError(`fetch: invalid redirect from ${request.url}`)
      request = next
      redirected = true
      hops += 1
      continue
    }
    if (isRedirect(started.status) && request.redirect === 'follow') {
      cancelStream(transport, started.streamId)
      throw new TypeError(`fetch: too many redirects from ${request.url}`)
    }
    return responseFor(started, request, signal, redirected, transport)
  }
}

const the_error = (error) => error

const toRequest = (input, init) => input instanceof Request && init === undefined ? input : new Request(input, init)

const fetchArgs = (request, uploadId, init) => ({
  url: request.url,
  method: request.method,
  headers: request.headers.toPairs(),
  body: uploadId === null ? request.bodyBytes : undefined,
  uploadId: uploadId ?? undefined,
  timeoutMs: timeout_ms(init),
})

const timeout_ms = (init) => {
  const value = Number(init?.timeoutMs)
  return Number.isFinite(value) && value > 0 ? value : undefined
}

const uploadPlan = (request, transport) => {
  if (transport.supportsUpload !== true) return null
  const stream = request._bodyStream()
  return stream === null ? null : { id: newUploadId(), stream }
}

const pump = (upload, transport) =>
  pumpUpload(upload.id, upload.stream, transport.upload).catch(uploadFailure(upload.id, transport))

const uploadFailure = (id, transport) => (error) => {
  cancelUpload(id, transport.upload)
  return error
}

const bufferedRequest = async (request) => {
  const body = await readAllBody(request._bodyStream())
  return new Request(request.url, {
    method: request.method,
    headers: request.headers,
    body,
    redirect: request.redirect,
  })
}

const withAcceptEncoding = (request) => {
  if (request.headers.has('accept-encoding')) return request
  const headers = new Headers(request.headers)
  headers.set('accept-encoding', DEFAULT_ACCEPT_ENCODING)
  return new Request(request.url, {
    method: request.method,
    headers,
    body: bodyInput(request),
    redirect: request.redirect,
  })
}

const bodyInput = (request) => request._bodyStream() ?? request.bodyBytes

const responseHead = (started) => new Response(null, { status: started.status, headers: started.headers })

const responseFor = (started, request, signal, redirected, transport) => {
  let detach = noop
  const raw = streamBody(transport.pull, transport.cancel, started.streamId, () => detach())
  const headers = new Headers(started.headers)
  const body = decodeBody(raw, headers)
  const response = new Response(body, {
    status: started.status,
    statusText: started.statusText,
    headers,
    url: started.url || request.url,
    redirected,
  })
  detach = attachAbort(signal, started.streamId, response, transport)
  return response
}

const attachAbort = (signal, streamId, response, transport) => {
  if (!signal) return noop
  const abort = () => {
    cancelStream(transport, streamId)
    response.body.cancel(abortReason(signal)).catch(noop)
  }
  if (signal.aborted) {
    abort()
    return noop
  }
  signal.addEventListener('abort', abort, { once: true })
  return () => signal.removeEventListener('abort', abort)
}

const cancelStream = (transport, streamId) => transport.cancel(streamId).catch(noop)

const abortReason = (signal) => signal.reason ?? new TypeError('fetch: aborted')

const throwIfAborted = (signal) => {
  if (signal?.aborted) throw abortReason(signal)
}

const noop = () => {}
